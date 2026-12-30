//! The Dashboard Manager: the conversation with Kepler.

use leptos::html;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;

use crate::{markdown, tauri};

/// What the backend sends as the `kepler` event.
#[derive(Deserialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Incoming {
    Ready,
    TextStart,
    Delta { text: String },
    Text { text: String },
    Tool {
        label: String,
        #[serde(default)]
        detail: Option<String>,
        #[serde(default)]
        doing: String,
    },
    Done { is_error: bool, text: Option<String> },
    Error { text: String },
    Created { project: crate::board::Project },
    Ask { request: String, label: String, detail: Option<String>, can_always: bool },
    Answered { request: String, text: String },
    Note { text: String },
    Exit,
}

/// How much Kepler may do without asking: (key, name, what it means).
const TRUST: [(&str, &str, &str); 3] = [
    ("ask", "Ask me first", "Kepler asks before changing files or running commands"),
    ("edits", "Edit freely", "Kepler changes files freely and asks before running commands"),
    ("auto", "Auto", "Claude decides what's safe and only asks about risky steps"),
];

#[derive(Serialize)]
struct TrustArgs {
    trust: String,
}

/// One line of Kepler's saved chat.
#[derive(Deserialize, Clone)]
struct Saved {
    who: String,
    text: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    pictures: Vec<String>,
}

/// One past chat (each time Arcmin was opened is one), for the History list.
#[derive(Deserialize, Clone, PartialEq)]
struct PastChat {
    id: String,
    started: u64,
    title: String,
    messages: usize,
    current: bool,
}

#[derive(Serialize)]
struct PastArgs {
    id: String,
}

/// A day and time people can read, like "Dec 14, 8:57 PM".
fn when(secs: u64) -> String {
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(secs as f64 * 1000.0));
    let options = js_sys::Object::new();
    for (key, value) in [("month", "short"), ("day", "numeric"), ("hour", "numeric"), ("minute", "2-digit")] {
        let _ = js_sys::Reflect::set(&options, &key.into(), &value.into());
    }
    date.to_locale_string("en-US", &options).into()
}

#[derive(Clone, Copy, PartialEq)]
enum Who {
    You,
    Kepler,
    Tool,
    Problem,
    /// A project Kepler set up; the text is its name.
    Created,
    /// Kepler asks the user's OK; the target is the question's id.
    Ask,
    /// A line from Arcmin, like a fresh start.
    Note,
}

/// One row of the conversation. Text is a signal so a reply can grow while it is written.
#[derive(Clone, Copy)]
struct Item {
    id: usize,
    who: Who,
    text: RwSignal<String>,
    live: RwSignal<bool>,
    /// For a project Kepler set up: its id.
    target: StoredValue<String>,
    /// Pictures the user sent with a message.
    pictures: StoredValue<Vec<String>>,
    /// For a question: what Kepler wants to do, whether "always allow" is offered, and the answer.
    detail: StoredValue<Option<String>>,
    can_always: StoredValue<bool>,
    answer: RwSignal<Option<String>>,
}

#[derive(Serialize)]
struct AnswerArgs {
    request: String,
    allow: bool,
    always: bool,
}

#[derive(Serialize)]
struct SendArgs<'a> {
    text: &'a str,
    pictures: Vec<String>,
}

#[derive(Serialize)]
struct LinkArgs {
    url: String,
}

const STARTERS: [(&str, &str); 4] = [
    ("Plan a new project", "I'd like to plan a new project. Can you walk me through it?"),
    ("What can you do?", "What can you help me with here in the Dashboard Manager?"),
    ("Fix a project", "One of my projects has a problem. Can you help me figure out what's wrong?"),
    ("Explain how Arcmin works", "How does Arcmin work, and what are helpers?"),
];

#[component]
pub fn DashboardManager() -> impl IntoView {
    let items = RwSignal::new(Vec::<Item>::new());
    let busy = RwSignal::new(false);
    // What Kepler is doing right now, in a few words, for beside the working dots (like a helper).
    let doing = RwSignal::new(None::<String>);
    let draft = RwSignal::new(String::new());
    // Pictures waiting to go with the next message.
    let tray = crate::attach::Tray::new();
    let next_id = StoredValue::new(0usize);
    let list_ref = NodeRef::<html::Div>::new();
    let follow = crate::follow::Follow::new();
    let input_ref = NodeRef::<html::Textarea>::new();

    // Rows are created under this component, not under whatever button was clicked (a starter
    // button disappears once the conversation begins, and its signals would go with it).
    let owner = StoredValue::new(Owner::current().expect("DashboardManager runs inside the app"));
    let push_for = move |who: Who, text: String, live: bool, target: String| {
        let id = next_id.get_value();
        next_id.set_value(id + 1);
        let (text, live, target, pictures, detail, can_always, answer) = owner.with_value(|o| {
            o.with(|| {
                (
                    RwSignal::new(text),
                    RwSignal::new(live),
                    StoredValue::new(target),
                    StoredValue::new(Vec::new()),
                    StoredValue::new(None),
                    StoredValue::new(false),
                    RwSignal::new(None),
                )
            })
        });
        items.update(|v| v.push(Item { id, who, text, live, target, pictures, detail, can_always, answer }));
    };
    let push = move |who: Who, text: String, live: bool| push_for(who, text, live, String::new());

    // How much Kepler may do without asking.
    let trust = RwSignal::new(String::new());
    leptos::task::spawn_local(async move {
        if let Ok(s) = tauri::call::<_, crate::settings::Settings>("settings_get", &()).await {
            trust.set(s.kepler_trust);
        }
    });
    let set_trust = move |key: &'static str| {
        let before = trust.get_untracked();
        trust.set(key.to_string());
        leptos::task::spawn_local(async move {
            if tauri::call::<_, ()>("kepler_trust", &TrustArgs { trust: key.to_string() }).await.is_err() {
                trust.set(before);
            }
        });
    };

    // The chat since Arcmin opened (it starts empty each time; older ones are under Past chats).
    leptos::task::spawn_local(async move {
        let Ok(saved) = tauri::call::<_, Vec<Saved>>("kepler_chat", &()).await else { return };
        // Anything said before the saved chat loaded stays after it.
        let fresh = items.get_untracked();
        items.set(Vec::new());
        for e in saved {
            match e.who.as_str() {
                "you" => {
                    push(Who::You, e.text, false);
                    if let Some(last) = items.with_untracked(|v| v.last().copied()) {
                        last.pictures.set_value(e.pictures.iter().map(|p| tauri::file_url(p)).collect());
                    }
                }
                "kepler" => push(Who::Kepler, e.text, false),
                "tool" => {
                    push(Who::Tool, e.text, false);
                    if let Some(last) = items.with_untracked(|v| v.last().copied()) {
                        last.detail.set_value(e.detail);
                    }
                }
                "problem" => push(Who::Problem, e.text, false),
                "note" => push(Who::Note, e.text, false),
                "created" => push_for(Who::Created, e.text, false, e.target.unwrap_or_default()),
                "ask" => {
                    push_for(Who::Ask, e.text, false, e.target.unwrap_or_default());
                    if let Some(last) = items.with_untracked(|v| v.last().copied()) {
                        last.detail.set_value(e.detail);
                        // Questions from an earlier run can't be answered now; an answer below fills in.
                        last.answer.set(Some("Not answered".into()));
                    }
                }
                "answered" => {
                    let request = e.target.unwrap_or_default();
                    if let Some(item) = items.with_untracked(|v| v.iter().rev().find(|i| i.who == Who::Ask && i.target.get_value() == request).copied()) {
                        item.answer.set(Some(e.text));
                    }
                }
                _ => {}
            }
        }
        items.update(|v| v.extend(fresh));
    });
    let nav = use_context::<crate::Nav>();
    // The reply being written right now, if any.
    let live_reply = move || {
        items.with_untracked(|v| v.last().copied()).filter(|i| i.who == Who::Kepler && i.live.get_untracked())
    };
    let settle = move || {
        if let Some(item) = live_reply() {
            item.live.set(false);
        }
    };

    tauri::listen_here::<Incoming>("kepler", move |msg| match msg {
            Incoming::Ready => {}
            Incoming::TextStart => {
                if live_reply().is_none() {
                    push(Who::Kepler, String::new(), true);
                }
            }
            Incoming::Delta { text } => match live_reply() {
                Some(item) => item.text.update(|t| t.push_str(&text)),
                None => push(Who::Kepler, text, true),
            },
            Incoming::Text { text } => {
                doing.set(Some("Thinking it over".into()));
                match live_reply() {
                    Some(item) => {
                        item.text.set(text);
                        item.live.set(false);
                    }
                    None => push(Who::Kepler, text, false),
                }
            }
            Incoming::Tool { label, detail, doing: now } => {
                settle();
                doing.set((!now.is_empty()).then_some(now));
                push(Who::Tool, label, false);
                if let Some(last) = items.with_untracked(|v| v.last().copied()) {
                    last.detail.set_value(detail);
                }
            }
            Incoming::Done { is_error, text } => {
                settle();
                busy.set(false);
                doing.set(None);
                if is_error {
                    push(Who::Problem, text.unwrap_or_else(|| "Something went wrong.".into()), false);
                }
            }
            Incoming::Error { text } => {
                if busy.get_untracked() {
                    settle();
                    busy.set(false);
                    push(Who::Problem, text, false);
                }
            }
            Incoming::Created { project } => {
                settle();
                push_for(Who::Created, project.name, false, project.id);
            }
            Incoming::Ask { request, label, detail, can_always } => {
                settle();
                push_for(Who::Ask, label, false, request);
                if let Some(last) = items.with_untracked(|v| v.last().copied()) {
                    last.detail.set_value(detail);
                    last.can_always.set_value(can_always);
                }
            }
            Incoming::Answered { request, text } => {
                if let Some(item) = items.with_untracked(|v| v.iter().rev().find(|i| i.who == Who::Ask && i.target.get_value() == request).copied()) {
                    item.answer.set(Some(text));
                }
            }
            Incoming::Note { text } => {
                settle();
                push(Who::Note, text, false);
            }
            Incoming::Exit => {
                settle();
                busy.set(false);
                doing.set(None);
                // Questions left open can't be answered any more.
                items.with_untracked(|v| {
                    for i in v.iter().filter(|i| i.who == Who::Ask && i.answer.get_untracked().is_none()) {
                        i.answer.set(Some("Not answered".into()));
                    }
                });
            }
    });

    // Keep the newest message in view, unless they have scrolled up to read.
    Effect::new(move |_| {
        items.with(|v| {
            if let Some(last) = v.last() {
                last.text.track();
            }
        });
        busy.track();
        if let Some(list) = list_ref.get() {
            follow.latest(&list);
        }
    });

    let send = move |text: String| {
        let text = text.trim().to_string();
        // Kepler reads messages sent while he works, like helpers do.
        if text.is_empty() && tray.is_empty() {
            return;
        }
        let pictures = tray.take();
        follow.resume();
        push(Who::You, text.clone(), false);
        if let Some(last) = items.with_untracked(|v| v.last().copied()) {
            last.pictures.set_value(pictures.clone());
        }
        draft.set(String::new());
        if !busy.get_untracked() {
            doing.set(Some("Thinking it over".into()));
        }
        busy.set(true);
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, Vec<String>>("kepler_send", &SendArgs { text: &text, pictures }).await {
                busy.set(false);
                push(Who::Problem, e, false);
            }
        });
    };

    // Someone asked to start something with Kepler from another page (like New project).
    if let Some(nav) = nav {
        Effect::new(move |_| {
            let ask = nav.kepler_ask.get();
            if busy.get() {
                return;
            }
            if let Some(text) = ask {
                nav.kepler_ask.set(None);
                send(text);
            }
        });
    }

    // Past chats, kept on the side to look back at.
    let past = RwSignal::new(Vec::<PastChat>::new());
    let viewing = RwSignal::new(None::<(PastChat, Vec<Saved>)>);
    let history_problem = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        busy.track();
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Vec<PastChat>>("kepler_history", &()).await {
                Ok(list) => {
                    past.set(list);
                    history_problem.set(None);
                }
                Err(e) => history_problem.set(Some(e)),
            }
        });
    });
    let open_past = move |chat: PastChat| {
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Vec<Saved>>("kepler_history_chat", &PastArgs { id: chat.id.clone() }).await {
                Ok(lines) => viewing.set(Some((chat, lines))),
                Err(e) => history_problem.set(Some(e)),
            }
        });
    };

    let stop = move |_| {
        leptos::task::spawn_local(async move {
            let _ = tauri::call::<_, ()>("kepler_stop", &()).await;
        });
    };

    let on_key = move |ev: web_sys::KeyboardEvent| {
        if ev.key() == "Enter" && !ev.shift_key() {
            ev.prevent_default();
            send(draft.get_untracked());
        }
    };

    // Links in replies open in the browser, never inside Arcmin's own window.
    let on_click = move |ev: web_sys::MouseEvent| {
        let Some(target) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return };
        if let Ok(Some(link)) = target.closest("a[href]") {
            ev.prevent_default();
            if let Some(url) = link.get_attribute("href") {
                leptos::task::spawn_local(async move {
                    let _ = tauri::call::<_, ()>("open_link", &LinkArgs { url }).await;
                });
            }
        }
    };

    let thinking = move || {
        busy.get()
            && items.with(|v| {
                !v.last().is_some_and(|i| {
                    (i.who == Who::Kepler && i.live.get() && !i.text.get().is_empty()) || (i.who == Who::Ask && i.answer.get().is_none())
                })
            })
    };

    view! {
        <section class="mission">
            <div class="kepler-card glass">
                <header class="kepler-head">
                    <div class="kepler-orb" class:working=move || busy.get()>
                        <span class="orb-core"></span>
                        <span class="orb-ring"><span class="orb-moon"></span></span>
                    </div>
                    <div class="kepler-title">
                        <h1>"Kepler"</h1>
                        <p>"Dashboard Manager"</p>
                    </div>
                    <div class="trust" role="radiogroup" aria-label="How much Kepler may do without asking">
                        {TRUST
                            .iter()
                            .map(|&(key, label, detail)| {
                                view! {
                                    <button
                                        class="trust-option"
                                        role="radio"
                                        aria-checked=move || (trust.get() == key).to_string()
                                        class:on=move || trust.get() == key
                                        title=detail
                                        on:click=move |_| set_trust(key)
                                    >
                                        {label}
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>
                    <Show when=move || busy.get()>
                        <button class="ghost-button" on:click=stop>"Stop"</button>
                    </Show>
                </header>

                <div
                    class="conversation"
                    node_ref=list_ref
                    on:click=on_click
                    on:scroll=move |_| {
                        if let Some(list) = list_ref.get_untracked() {
                            follow.scrolled(&list);
                        }
                    }
                    on:wheel=move |ev| {
                        if ev.delta_y() < 0.0 {
                            follow.reached();
                        }
                    }
                    on:touchstart=move |_| follow.reached()
                    on:pointerdown=move |ev| {
                        // A press on the list itself, not on a message in it, is the scrollbar.
                        if ev.target() == ev.current_target() {
                            follow.reached();
                        }
                    }
                >
                    <Show when=move || items.with(|v| v.is_empty())>
                        <div class="welcome">
                            <h2>"Hi, I'm Kepler."</h2>
                            <p>"Tell me what you want to make, or pick a place to start."</p>
                            <div class="starters">
                                {STARTERS
                                    .iter()
                                    .map(|(label, prompt)| {
                                        let prompt = prompt.to_string();
                                        view! {
                                            <button class="chip" on:click=move |_| send(prompt.clone())>
                                                {*label}
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        </div>
                    </Show>
                    <For each=move || items.get() key=|item| item.id let:item>
                        {move || match item.who {
                            Who::You => view! {
                                <div class="bubble you">
                                    <crate::attach::SentPictures urls=item.pictures.get_value() />
                                    {move || item.text.get()}
                                </div>
                            }
                            .into_any(),
                            Who::Kepler => {
                                let active = Signal::derive(move || {
                                    !busy.get() && items.with(|v| v.last().map(|l| l.id)) == Some(item.id)
                                });
                                view! {
                                    <div
                                        class="bubble kepler"
                                        class:live=move || item.live.get()
                                        class:empty=move || item.text.with(|t| split_choices(t).0.trim().is_empty())
                                        inner_html=move || item.text.with(|t| markdown::to_html(&split_choices(t).0))
                                    ></div>
                                    {move || {
                                        if item.live.get() {
                                            return None;
                                        }
                                        item.text.with(|t| split_choices(t).1).map(|(multi, options)| {
                                            view! {
                                                <ChoiceBar
                                                    multi=multi
                                                    options=options
                                                    active=active
                                                    on_pick=Callback::new(move |answer: String| send(answer))
                                                    on_type=Callback::new(move |_: ()| {
                                                        if let Some(input) = input_ref.get_untracked() {
                                                            let _ = input.focus();
                                                        }
                                                    })
                                                />
                                            }
                                        })
                                    }}
                                }
                                .into_any()
                            }
                            Who::Tool => view! {
                                <div class="tool-chip" title=item.detail.get_value().unwrap_or_default()>
                                    <span class="tool-dot"></span>
                                    <span>{move || item.text.get()}</span>
                                    {item.detail.get_value().map(|d| view! { <code class="tool-detail">{d}</code> })}
                                </div>
                            }
                            .into_any(),
                            Who::Problem => view! { <div class="bubble problem">{move || item.text.get()}</div> }.into_any(),
                            Who::Note => view! { <div class="note-line">{move || item.text.get()}</div> }.into_any(),
                            Who::Ask => {
                                let reply = move |allow: bool, always: bool| {
                                    let request = item.target.get_value();
                                    leptos::task::spawn_local(async move {
                                        if let Err(e) = tauri::call::<_, ()>("kepler_answer", &AnswerArgs { request, allow, always }).await {
                                            item.answer.set(Some(e));
                                        }
                                    });
                                };
                                view! {
                                    <div class="ask-card" class:done=move || item.answer.get().is_some()>
                                        <p class="ask-label"><span class="ask-icon"></span>{move || item.text.get()}</p>
                                        {item.detail.get_value().map(|d| view! { <pre class="ask-detail">{d}</pre> })}
                                        {move || match item.answer.get() {
                                            Some(a) => view! { <p class="ask-answer">{a}</p> }.into_any(),
                                            None => view! {
                                                <div class="ask-buttons">
                                                    <button class="primary small" on:click=move |_| reply(true, false)>"Allow"</button>
                                                    {item.can_always.get_value().then(|| view! {
                                                        <button class="ghost-button" on:click=move |_| reply(true, true)>"Always allow"</button>
                                                    })}
                                                    <button class="ghost-button no" on:click=move |_| reply(false, false)>"No"</button>
                                                </div>
                                            }
                                            .into_any(),
                                        }}
                                    </div>
                                }
                                .into_any()
                            }
                            Who::Created => view! {
                                <div class="created-card">
                                    <span class="created-star"></span>
                                    <span class="created-text">
                                        <strong>{move || item.text.get()}</strong>
                                        " is set up and waiting on your Projects board."
                                    </span>
                                    <button
                                        class="primary small"
                                        on:click=move |_| {
                                            if let Some(nav) = nav {
                                                nav.open_project(item.target.get_value());
                                            }
                                        }
                                    >
                                        "Open it"
                                    </button>
                                </div>
                            }
                            .into_any(),
                        }}
                    </For>
                    <Show when=thinking>
                        <div class="thinking-row">
                            <div class="thinking" aria-hidden="true">
                                <span></span>
                                <span></span>
                                <span></span>
                            </div>
                            {move || {
                                let text = doing.get().unwrap_or_else(|| "Working on it".into());
                                view! { <span class="thinking-text" role="status">{text}</span> }
                            }}
                        </div>
                    </Show>
                    {follow.button(list_ref)}
                </div>

                <crate::attach::TrayView tray=tray />
                <div
                    class="composer"
                    class:dropping=move || tray.dropping.get()
                    on:dragover=move |ev| tray.drag_over(ev)
                    on:dragleave=move |_| tray.dropping.set(false)
                    on:drop=move |ev| tray.drop(ev)
                >
                    <crate::attach::AttachButton tray=tray />
                    <textarea
                        node_ref=input_ref
                        rows="1"
                        on:paste=move |ev| tray.paste(ev)
                        placeholder="Ask Kepler anything\u{2026}"
                        prop:value=move || draft.get()
                        on:input:target=move |ev| draft.set(ev.target().value())
                        on:keydown=on_key
                    ></textarea>
                    <button
                        class="send"
                        disabled=move || draft.with(|d| d.trim().is_empty()) && tray.is_empty()
                        on:click=move |_| send(draft.get_untracked())
                        aria-label="Send"
                    >
                        <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
                            <path d="M4 12h13M12 5l7 7-7 7" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" />
                        </svg>
                    </button>
                </div>
            </div>

            <aside class="history-panel glass" class:reading=move || viewing.with(|v| v.is_some()) aria-label="Past chats">
                <div class="history-head">
                    {move || match viewing.get() {
                        Some((chat, _)) => view! {
                            <button class="ghost-button small" on:click=move |_| viewing.set(None)>"Back"</button>
                            <span class="history-title">{when(chat.started)}</span>
                        }
                        .into_any(),
                        None => view! { <span class="history-title">"Past chats"</span> }.into_any(),
                    }}
                </div>
                {move || history_problem.get().map(|p| view! { <p class="history-empty">{p}</p> })}
                {move || match viewing.get() {
                    Some((_, lines)) => view! {
                        <div class="history-chat" on:click=on_click>
                            {lines
                                .into_iter()
                                .filter_map(|e| match e.who.as_str() {
                                    "you" => Some(view! { <div class="bubble you">{e.text}</div> }.into_any()),
                                    "kepler" => Some(
                                        view! { <div class="bubble kepler" inner_html=markdown::to_html(&split_choices(&e.text).0)></div> }.into_any(),
                                    ),
                                    "tool" => Some(
                                        view! {
                                            <div class="tool-chip" title=e.detail.clone().unwrap_or_default()>
                                                <span class="tool-dot"></span>
                                                <span>{e.text}</span>
                                            </div>
                                        }
                                        .into_any(),
                                    ),
                                    "problem" => Some(view! { <div class="bubble problem">{e.text}</div> }.into_any()),
                                    "note" => Some(view! { <div class="note-line">{e.text}</div> }.into_any()),
                                    "created" => Some(view! { <div class="note-line">{format!("Kepler set up {}", e.text)}</div> }.into_any()),
                                    _ => None,
                                })
                                .collect_view()}
                        </div>
                    }
                    .into_any(),
                    None => view! {
                        <div class="history-list">
                            <Show when=move || past.with(|p| p.is_empty()) && history_problem.with(|p| p.is_none())>
                                <p class="history-empty">"No past chats yet. Each time you open Arcmin, your chat with Kepler is saved here."</p>
                            </Show>
                            <For each=move || past.get() key=|c| (c.id.clone(), c.messages) let:chat>
                                {
                                    let open = chat.clone();
                                    view! {
                                        <button class="history-item" on:click=move |_| open_past(open.clone())>
                                            <span class="history-when">
                                                {when(chat.started)}
                                                {chat.current.then(|| view! { <span class="history-now">"This chat"</span> })}
                                            </span>
                                            <span class="history-name">{chat.title.clone()}</span>
                                            <span class="history-count">
                                                {match chat.messages {
                                                    1 => "1 message".to_string(),
                                                    n => format!("{n} messages"),
                                                }}
                                            </span>
                                        </button>
                                    }
                                }
                            </For>
                            <p class="history-foot">"Choose how many chats to keep in Settings."</p>
                        </div>
                    }
                    .into_any(),
                }}
            </aside>
        </section>
    }
}

/// One answer Kepler offers.
#[derive(Clone, PartialEq)]
pub(crate) struct Choice {
    pub label: String,
    pub detail: Option<String>,
}

/// Split a reply into the text to show and the answers to click, from its `<choices>` block.
/// While the block is still being written, it is hidden instead of shown as raw text.
pub(crate) fn split_choices(text: &str) -> (String, Option<(bool, Vec<Choice>)>) {
    let start = match text.find("<choices") {
        Some(i) => i,
        None => {
            // Hide a tag that has only partly arrived, like "<cho".
            let cut = text.rfind('<').filter(|&i| "<choices".starts_with(&text[i..]));
            return (text[..cut.unwrap_or(text.len())].to_string(), None);
        }
    };
    let body = text[..start].trim_end().to_string();
    let rest = &text[start..];
    let Some(tag_end) = rest.find('>') else { return (body, None) };
    let multi = rest[..tag_end].contains("multi");
    let inner = &rest[tag_end + 1..];
    let Some(close) = inner.find("</choices>") else { return (body, None) };
    let options: Vec<Choice> = inner[..close]
        .lines()
        .filter_map(|line| {
            let mut line = line.trim().trim_start_matches(['-', '*', '\u{2022}']).trim();
            if line.starts_with(|c: char| c.is_ascii_digit()) {
                line = line.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ')']).trim();
            }
            if line.is_empty() {
                return None;
            }
            let (label, detail) = match line.split_once(':') {
                Some((l, d)) if !d.trim().is_empty() => (l.trim(), Some(d.trim().to_string())),
                _ => (line.trim_end_matches(':'), None),
            };
            let label = label.trim_matches('*').trim().to_string();
            Some(Choice { label, detail })
        })
        .collect();
    (body, (!options.is_empty()).then_some((multi, options)))
}

/// "A", "A and B", "A, B and C".
fn join_answers(labels: Vec<String>) -> String {
    match labels.len() {
        0 => String::new(),
        1 => labels[0].clone(),
        n => format!("{} and {}", labels[..n - 1].join(", "), labels[n - 1]),
    }
}

/// Answers to a question as big buttons: one click answers. With `multi`, pick several and send.
/// Typing an answer instead is always offered. Once answered, the buttons stay as a faded record.
#[component]
pub(crate) fn ChoiceBar(
    multi: bool,
    options: Vec<Choice>,
    #[prop(into)] active: Signal<bool>,
    on_pick: Callback<String>,
    on_type: Callback<()>,
) -> impl IntoView {
    let picked = RwSignal::new(Vec::<usize>::new());
    let options = StoredValue::new(options);
    let buttons = options.with_value(|opts| {
        opts.iter()
            .enumerate()
            .map(|(i, choice)| {
                let label = choice.label.clone();
                view! {
                    <button
                        class="choice"
                        class:on=move || picked.with(|p| p.contains(&i))
                        style=format!("animation-delay:{}ms", 80 * i)
                        disabled=move || !active.get()
                        on:click=move |_| {
                            if multi {
                                picked.update(|p| match p.iter().position(|&x| x == i) {
                                    Some(k) => {
                                        p.remove(k);
                                    }
                                    None => p.push(i),
                                });
                            } else {
                                picked.set(vec![i]);
                                on_pick.run(label.clone());
                            }
                        }
                    >
                        {multi.then(|| view! { <span class="tick"></span> })}
                        <span class="choice-text">
                            <span class="choice-label">{choice.label.clone()}</span>
                            {choice.detail.clone().map(|d| view! { <span class="choice-detail">{d}</span> })}
                        </span>
                    </button>
                }
            })
            .collect_view()
    });
    let send_picked = move |_| {
        let mut chosen = picked.get_untracked();
        chosen.sort_unstable();
        let labels = options.with_value(|o| chosen.iter().map(|&i| o[i].label.clone()).collect());
        on_pick.run(join_answers(labels));
    };

    view! {
        <div class="choices" class:done=move || !active.get() class:multi=multi>
            {buttons}
            <div class="choice-row">
                <button class="choice-own" disabled=move || !active.get() on:click=move |_| on_type.run(())>
                    "Type my own answer"
                </button>
                {multi.then(|| view! {
                    <button
                        class="choice-send"
                        disabled=move || !active.get() || picked.with(|p| p.is_empty())
                        on:click=send_picked
                    >
                        {move || match picked.with(|p| p.len()) {
                            0 => "Pick one or more".to_string(),
                            1 => "Send 1 answer".to_string(),
                            n => format!("Send {n} answers"),
                        }}
                    </button>
                })}
            </div>
        </div>
    }
}
