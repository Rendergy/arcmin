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
    Tool { label: String },
    Done { is_error: bool, text: Option<String> },
    Error { text: String },
    Exit,
}

#[derive(Clone, Copy, PartialEq)]
enum Who {
    You,
    Kepler,
    Tool,
    Problem,
}

/// One row of the conversation. Text is a signal so a reply can grow while it is written.
#[derive(Clone, Copy)]
struct Item {
    id: usize,
    who: Who,
    text: RwSignal<String>,
    live: RwSignal<bool>,
}

#[derive(Serialize)]
struct SendArgs<'a> {
    text: &'a str,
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
    let draft = RwSignal::new(String::new());
    let next_id = StoredValue::new(0usize);
    let list_ref = NodeRef::<html::Div>::new();
    let input_ref = NodeRef::<html::Textarea>::new();

    // Rows are created under this component, not under whatever button was clicked (a starter
    // button disappears once the conversation begins, and its signals would go with it).
    let owner = StoredValue::new(Owner::current().expect("DashboardManager runs inside the app"));
    let push = move |who: Who, text: String, live: bool| {
        let id = next_id.get_value();
        next_id.set_value(id + 1);
        let (text, live) = owner.with_value(|o| o.with(|| (RwSignal::new(text), RwSignal::new(live))));
        items.update(|v| v.push(Item { id, who, text, live }));
    };
    // The reply being written right now, if any.
    let live_reply = move || {
        items.with_untracked(|v| v.last().copied()).filter(|i| i.who == Who::Kepler && i.live.get_untracked())
    };
    let settle = move || {
        if let Some(item) = live_reply() {
            item.live.set(false);
        }
    };

    leptos::task::spawn_local(async move {
        tauri::listen::<Incoming>("kepler", move |msg| match msg {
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
            Incoming::Text { text } => match live_reply() {
                Some(item) => {
                    item.text.set(text);
                    item.live.set(false);
                }
                None => push(Who::Kepler, text, false),
            },
            Incoming::Tool { label } => {
                settle();
                push(Who::Tool, label, false);
            }
            Incoming::Done { is_error, text } => {
                settle();
                busy.set(false);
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
            Incoming::Exit => {
                settle();
                busy.set(false);
            }
        })
        .await;
    });

    // Keep the newest message in view.
    Effect::new(move |_| {
        items.with(|v| {
            if let Some(last) = v.last() {
                last.text.track();
            }
        });
        busy.track();
        if let Some(list) = list_ref.get() {
            list.set_scroll_top(list.scroll_height());
        }
    });

    let send = move |text: String| {
        let text = text.trim().to_string();
        if text.is_empty() || busy.get_untracked() {
            return;
        }
        push(Who::You, text.clone(), false);
        draft.set(String::new());
        busy.set(true);
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("kepler_send", &SendArgs { text: &text }).await {
                busy.set(false);
                push(Who::Problem, e, false);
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
        busy.get() && items.with(|v| !v.last().is_some_and(|i| i.who == Who::Kepler && i.live.get() && !i.text.get().is_empty()))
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
                    <Show when=move || busy.get()>
                        <button class="ghost-button" on:click=stop>"Stop"</button>
                    </Show>
                </header>

                <div class="conversation" node_ref=list_ref on:click=on_click>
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
                            Who::You => view! { <div class="bubble you">{move || item.text.get()}</div> }.into_any(),
                            Who::Kepler => view! {
                                <div
                                    class="bubble kepler"
                                    class:live=move || item.live.get()
                                    class:empty=move || item.text.with(|t| t.trim().is_empty())
                                    inner_html=move || markdown::to_html(&item.text.get())
                                ></div>
                            }
                            .into_any(),
                            Who::Tool => view! {
                                <div class="tool-chip"><span class="tool-dot"></span>{move || item.text.get()}</div>
                            }
                            .into_any(),
                            Who::Problem => view! { <div class="bubble problem">{move || item.text.get()}</div> }.into_any(),
                        }}
                    </For>
                    <Show when=thinking>
                        <div class="thinking" aria-label="Kepler is thinking">
                            <span></span>
                            <span></span>
                            <span></span>
                        </div>
                    </Show>
                </div>

                <div class="composer">
                    <textarea
                        node_ref=input_ref
                        rows="1"
                        placeholder="Ask Kepler anything\u{2026}"
                        prop:value=move || draft.get()
                        on:input:target=move |ev| draft.set(ev.target().value())
                        on:keydown=on_key
                    ></textarea>
                    <button
                        class="send"
                        disabled=move || busy.get() || draft.with(|d| d.trim().is_empty())
                        on:click=move |_| send(draft.get_untracked())
                        aria-label="Send"
                    >
                        <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
                            <path d="M4 12h13M12 5l7 7-7 7" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" />
                        </svg>
                    </button>
                </div>
            </div>
        </section>
    }
}
