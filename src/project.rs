//! Inside a project: its solar system, its helpers, and the conversation with whichever helper is
//! picked.
//!
//! The solar system fills the screen. Click a helper's ship or planet and their conversation
//! slides in beside it. Helpers really build: they change the project's files and run commands.
//! When one needs an OK, their ship sends up a flare and the question shows up in the
//! conversation with Allow, Always allow here, and No.

use leptos::html;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;

use crate::board::{kind_label, Project};
use crate::kepler::{split_choices, ChoiceBar};
use crate::system::{star_detail, star_title, Hit, ShipData, SolarSystem, SystemData};
use crate::{markdown, tauri};

#[derive(Deserialize, Clone, PartialEq)]
struct HelperInfo {
    id: String,
    name: String,
    hue: u16,
    #[serde(default)]
    working: bool,
    #[serde(default)]
    waiting: bool,
    #[serde(default)]
    specialty: Option<String>,
}

#[derive(Deserialize, Clone)]
struct SavedEntry {
    who: String,
    text: String,
    detail: Option<String>,
    request: Option<String>,
    #[serde(default)]
    pictures: Vec<String>,
}

#[derive(Deserialize)]
struct ChatData {
    entries: Vec<SavedEntry>,
    open: Vec<String>,
    working: bool,
    /// Older lines that were left out.
    #[serde(default)]
    earlier: usize,
}

/// How many rows a conversation shows when it opens, and how many it may grow to before the oldest
/// leave the screen again. A long project's chat runs to thousands of rows, and drawing them all
/// slowed the whole window down. Every row stays saved: "Show earlier messages" brings more back.
const SHOWN: usize = 300;
const SHOWN_MOST: usize = 400;

#[derive(Deserialize, Clone)]
struct Incoming {
    project: String,
    helper: String,
    #[serde(flatten)]
    out: Out,
}

#[derive(Deserialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Out {
    TextStart,
    Delta { text: String },
    Text { text: String },
    Tool { label: String, detail: Option<String>, doing: String },
    Ask { request: String, label: String, detail: Option<String>, can_always: bool },
    Answered { request: String, text: String },
    Note { text: String },
    Done { is_error: bool, text: Option<String> },
    Problem { text: String },
    Specialty { text: String },
    Started { note: String },
    Exit,
}

#[derive(Clone, Copy, PartialEq)]
enum Who {
    You,
    Helper,
    Tool,
    Ask,
    Note,
    Problem,
}

/// One row of the conversation.
#[derive(Clone)]
struct Item {
    id: usize,
    who: Who,
    text: RwSignal<String>,
    live: RwSignal<bool>,
    detail: Option<String>,
    request: Option<String>,
    can_always: bool,
    /// For a question: how the user answered, once they have.
    answer: RwSignal<Option<String>>,
    /// Pictures the user sent with a message (addresses the window can show).
    pictures: Vec<String>,
}

#[derive(Serialize)]
struct ProjectArgs {
    project: String,
}

#[derive(Serialize)]
struct HireArgs {
    project: String,
    specialty: Option<String>,
}

/// Specialties to hire for, by kind of project: (label, detail).
fn specialties(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "game" => &[
            ("Game design", "Rules, levels, what makes it fun"),
            ("UI design", "Menus, buttons, screens"),
            ("Gameplay programming", "Making the game work"),
            ("Art and visuals", "Models, effects, the look"),
            ("Sound and music", "Effects and soundtrack"),
            ("Testing and fixing", "Finding and fixing bugs"),
        ],
        "website" => &[
            ("Page design", "Layout, colors, the look"),
            ("Writing", "Words on every page"),
            ("Interactive features", "Forms, menus, animations"),
            ("Getting found", "Search engines and speed"),
            ("Testing and fixing", "Finding and fixing bugs"),
        ],
        "app" => &[
            ("UI design", "Screens, buttons, the look"),
            ("Features", "Making it work"),
            ("Data and saving", "Accounts, storage, syncing"),
            ("Testing and fixing", "Finding and fixing bugs"),
        ],
        _ => &[
            ("UI design", "Screens, buttons, the look"),
            ("Game design", "Rules, levels, fun"),
            ("Programming", "Making it all work"),
            ("Art and visuals", "Pictures, effects, style"),
            ("Testing and fixing", "Finding and fixing bugs"),
        ],
    }
}

#[derive(Serialize)]
struct HelperArgs {
    project: String,
    helper: String,
}

#[derive(Serialize)]
struct ChatArgs {
    project: String,
    helper: String,
    /// Only the newest lines, this many.
    last: usize,
}

#[derive(Serialize)]
struct SendArgs {
    project: String,
    helper: String,
    text: String,
    pictures: Vec<String>,
}

#[derive(Serialize)]
struct AnswerArgs {
    project: String,
    helper: String,
    request: String,
    allow: bool,
    always: bool,
}

#[derive(Serialize)]
struct FolderArgs {
    id: String,
    pick: bool,
}

#[derive(Serialize)]
struct TrustArgs {
    id: String,
    trust: String,
}

#[derive(Serialize)]
struct IdArgs {
    id: String,
}

#[derive(Serialize)]
struct LinkArgs {
    url: String,
}

#[derive(Serialize)]
struct SuggestionArgs {
    project: String,
    id: String,
    yes: bool,
}

#[derive(Serialize)]
struct OfferArgs {
    project: String,
    on: bool,
}

#[derive(Deserialize)]
struct SystemChanged {
    project: String,
}

const TRUST: [(&str, &str, &str); 3] = [
    ("ask", "Ask me first", "Helpers ask before changing files or running commands"),
    ("edits", "Edit freely", "Helpers change files freely and ask before running commands"),
    ("auto", "Auto", "Claude decides what's safe and only asks about risky steps"),
];

const STARTERS: [(&str, &str); 3] = [
    ("Start building", "Let's start building this project. Ask me what you need to know first."),
    ("Look around", "Take a look at what's in this project's folder and tell me what you find, in plain words."),
    ("Fix something", "Something in this project isn't working. Help me find it and fix it."),
];

#[component]
pub fn ProjectView(project: Project, on_back: Callback<()>, on_change: Callback<Project>) -> impl IntoView {
    let project = RwSignal::new(project);
    let pid = StoredValue::new(project.get_untracked().id.clone());
    let helpers = RwSignal::new(Vec::<HelperInfo>::new());
    let selected = RwSignal::new(None::<String>);
    let items = RwSignal::new(Vec::<Item>::new());
    // Whether the conversation has older rows that aren't on screen.
    let earlier = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let draft = RwSignal::new(String::new());
    // Pictures waiting to go with the next message.
    let tray = crate::attach::Tray::new();
    // Design Mockups for this project, and the one open on its page.
    let mockups = RwSignal::new(Vec::<crate::mockups::MockupSet>::new());
    let mockup_open = RwSignal::new(None::<String>);
    // What each working helper is up to, in a few words.
    let doing = RwSignal::new(std::collections::HashMap::<String, String>::new());
    let set_doing = move |helper: &str, text: Option<&str>| {
        doing.update(|m| match text {
            Some(t) => {
                m.insert(helper.to_string(), t.to_string());
            }
            None => {
                m.remove(helper);
            }
        });
    };
    let nav = use_context::<crate::Nav>();
    let problem = RwSignal::new(None::<String>);
    let confirm_home = RwSignal::new(false);
    let next_id = StoredValue::new(0usize);
    let list_ref = NodeRef::<html::Div>::new();
    let follow = crate::follow::Follow::new();
    let input_ref = NodeRef::<html::Textarea>::new();
    let owner = StoredValue::new(Owner::current().expect("ProjectView runs inside the app"));
    let system = RwSignal::new(None::<SystemData>);
    // The conversation panel beside the solar system.
    let panel = RwSignal::new(false);
    let fit_view = RwSignal::new(0u32);
    // A rocket the user opened, and whether they've answered its idea yet.
    let rocket = RwSignal::new(None::<String>);
    let rocket_answered = RwSignal::new(false);
    // A planet whose helper has gone home.
    let planet_card = RwSignal::new(None::<String>);
    // Hiring a new helper: the specialty being typed.
    let hiring = RwSignal::new(false);
    let hire_text = RwSignal::new(String::new());

    let push = move |who: Who, text: String, live: bool, detail: Option<String>, request: Option<String>, can_always: bool, answer: Option<String>| {
        let id = next_id.get_value();
        next_id.set_value(id + 1);
        let (text, live, answer) = owner.with_value(|o| o.with(|| (RwSignal::new(text), RwSignal::new(live), RwSignal::new(answer))));
        let mut cut = false;
        items.update(|v| {
            v.push(Item { id, who, text, live, detail, request, can_always, answer, pictures: Vec::new() });
            // Too many rows: the oldest leave the screen (they stay saved), unless the reader is
            // looking back at them right now.
            if v.len() > SHOWN_MOST && follow.following() {
                v.drain(..v.len() - SHOWN);
                cut = true;
            }
        });
        if cut {
            earlier.set(true);
        }
    };
    let say = move |who: Who, text: String| push(who, text, false, None, None, false, None);
    let live_reply = move || items.with_untracked(|v| v.last().cloned()).filter(|i| i.who == Who::Helper && i.live.get_untracked());
    let settle = move || {
        if let Some(item) = live_reply() {
            item.live.set(false);
        }
    };
    let set_flags = move |helper: &str, working: Option<bool>, waiting: Option<bool>| {
        helpers.update(|list| {
            if let Some(h) = list.iter_mut().find(|h| h.id == helper) {
                if let Some(w) = working {
                    h.working = w;
                }
                if let Some(w) = waiting {
                    h.waiting = w;
                }
            }
        });
    };

    let helper_name = move || {
        let id = selected.get()?;
        helpers.with(|l| l.iter().find(|h| h.id == id).map(|h| h.name.clone()))
    };

    // Put saved lines of a conversation on screen.
    let fill = move |chat: ChatData| {
        // Answers are saved as notes that point at their question.
        let answers: Vec<(String, String)> =
            chat.entries.iter().filter(|e| e.who == "note").filter_map(|e| Some((e.request.clone()?, e.text.clone()))).collect();
        for e in chat.entries {
            match e.who.as_str() {
                "you" => {
                    say(Who::You, e.text);
                    let urls: Vec<String> = e.pictures.iter().map(|p| tauri::file_url(p)).collect();
                    if !urls.is_empty() {
                        items.update(|v| {
                            if let Some(last) = v.last_mut() {
                                last.pictures = urls;
                            }
                        });
                    }
                }
                "helper" => say(Who::Helper, e.text),
                "tool" => push(Who::Tool, e.text, false, e.detail, None, false, None),
                "problem" => say(Who::Problem, e.text),
                "note" if e.request.is_none() => say(Who::Note, e.text),
                "ask" => {
                    let request = e.request.clone().unwrap_or_default();
                    let answer = if chat.open.contains(&request) {
                        None
                    } else {
                        Some(answers.iter().find(|(r, _)| *r == request).map(|(_, t)| t.clone()).unwrap_or_else(|| "Not answered".into()))
                    };
                    push(Who::Ask, e.text, false, e.detail, Some(request), true, answer)
                }
                _ => {}
            }
        }
        busy.set(chat.working);
        earlier.set(chat.earlier > 0);
    };

    // Open one helper's conversation from what was saved: its newest rows.
    let open_chat = move |helper: String| {
        selected.set(Some(helper.clone()));
        follow.resume();
        items.set(Vec::new());
        earlier.set(false);
        busy.set(false);
        confirm_home.set(false);
        leptos::task::spawn_local(async move {
            let args = ChatArgs { project: pid.get_value(), helper: helper.clone(), last: SHOWN };
            let Ok(chat) = tauri::call::<_, ChatData>("helper_chat", &args).await else { return };
            if selected.get_untracked().as_deref() != Some(helper.as_str()) {
                return;
            }
            fill(chat);
        });
    };

    // "Show earlier messages": bring back another screenful of older rows, and leave the reader
    // looking at the same message as before.
    let show_earlier = move |_| {
        let Some(helper) = selected.get_untracked() else { return };
        let Some(list) = list_ref.get_untracked() else { return };
        follow.reached();
        let args = ChatArgs { project: pid.get_value(), helper: helper.clone(), last: items.with_untracked(|v| v.len()) + SHOWN };
        leptos::task::spawn_local(async move {
            let Ok(chat) = tauri::call::<_, ChatData>("helper_chat", &args).await else { return };
            if selected.get_untracked().as_deref() != Some(helper.as_str()) {
                return;
            }
            // A reply that is being written right now isn't saved yet: carry it over.
            let writing = live_reply();
            let from_end = list.scroll_height() - list.scroll_top();
            let unseen = follow.unseen.get_untracked();
            items.set(Vec::new());
            fill(chat);
            if let Some(item) = writing {
                items.update(|v| v.push(item));
            }
            // Once the rows are drawn, the list is taller: stay the same distance from its end.
            set_timeout(
                move || {
                    let _ = web_sys::HtmlElement::style(&list).set_property("scroll-behavior", "auto");
                    list.set_scroll_top(list.scroll_height() - from_end);
                    let _ = web_sys::HtmlElement::style(&list).remove_property("scroll-behavior");
                    // Older rows coming back are not a new message.
                    follow.unseen.set(unseen);
                },
                std::time::Duration::ZERO,
            );
        });
    };

    let load_helpers = move |pick_first: bool| {
        leptos::task::spawn_local(async move {
            if project.with_untracked(|p| p.folder.is_none()) {
                return;
            }
            let list = tauri::call::<_, Vec<HelperInfo>>("helpers_list", &ProjectArgs { project: pid.get_value() }).await.unwrap_or_default();
            // A new project has nobody yet: start by hiring someone.
            if list.is_empty() {
                hiring.set(true);
            }
            let first = list.first().map(|h| h.id.clone());
            helpers.set(list);
            if pick_first {
                if let Some(id) = first {
                    open_chat(id);
                }
            }
        });
    };
    load_helpers(true);

    let load_system = move || {
        leptos::task::spawn_local(async move {
            if let Ok(s) = tauri::call::<_, SystemData>("system_get", &ProjectArgs { project: pid.get_value() }).await {
                // A brand-new system with a helper: open the conversation so there's somewhere to start.
                if system.get_untracked().is_none() && s.planets.is_empty() && helpers.with_untracked(|l| !l.is_empty()) {
                    panel.set(true);
                }
                system.set(Some(s));
            }
        });
    };
    load_system();
    tauri::listen_here::<SystemChanged>("system", move |msg| {
        if msg.project == pid.get_value() {
            load_system();
        }
    });

    leptos::task::spawn_local(async move {
        if let Ok(list) = tauri::call::<_, Vec<crate::mockups::MockupSet>>("mockups_list", &ProjectArgs { project: pid.get_value() }).await {
            mockups.set(list);
        }
    });
    tauri::listen_here::<crate::mockups::MockupChanged>("mockups", move |msg| {
        if msg.project != pid.get_value() {
            return;
        }
        mockups.update(|l| match l.iter_mut().find(|s| s.id == msg.set.id) {
            Some(s) => *s = msg.set,
            None => l.push(msg.set),
        });
    });

    tauri::listen_here::<Incoming>("helper", move |msg| {
        if msg.project != pid.get_value() {
            return;
        }
        let here = selected.get_untracked().as_deref() == Some(msg.helper.as_str());
        match msg.out {
            Out::TextStart if here => {
                if live_reply().is_none() {
                    push(Who::Helper, String::new(), true, None, None, false, None);
                }
            }
            Out::Delta { text } if here => match live_reply() {
                Some(item) => item.text.update(|t| t.push_str(&text)),
                None => push(Who::Helper, text, true, None, None, false, None),
            },
            Out::Text { text } => {
                set_doing(&msg.helper, Some("Thinking it over"));
                if here {
                    match live_reply() {
                        Some(item) => {
                            item.text.set(text);
                            item.live.set(false);
                        }
                        None => say(Who::Helper, text),
                    }
                }
            }
            Out::Tool { label, detail, doing: now } => {
                set_doing(&msg.helper, Some(&now));
                if here {
                    settle();
                    push(Who::Tool, label, false, detail, None, false, None);
                }
            }
            Out::Ask { request, label, detail, can_always } => {
                set_flags(&msg.helper, None, Some(true));
                if here {
                    settle();
                    push(Who::Ask, label, false, detail, Some(request), can_always, None);
                }
            }
            Out::Answered { request, text } => {
                set_flags(&msg.helper, None, Some(false));
                if here {
                    items.with_untracked(|v| {
                        if let Some(item) = v.iter().find(|i| i.request.as_deref() == Some(request.as_str())) {
                            item.answer.set(Some(text));
                        }
                    });
                }
            }
            Out::Note { text } if here => say(Who::Note, text),
            Out::Started { note } => {
                set_flags(&msg.helper, Some(true), None);
                set_doing(&msg.helper, Some("Thinking it over"));
                if here {
                    say(Who::Note, note);
                    busy.set(true);
                }
            }
            Out::Specialty { text } => helpers.update(|l| {
                if let Some(h) = l.iter_mut().find(|h| h.id == msg.helper) {
                    h.specialty = Some(text);
                }
            }),
            Out::Done { is_error, text } => {
                set_flags(&msg.helper, Some(false), Some(false));
                set_doing(&msg.helper, None);
                if here {
                    settle();
                    busy.set(false);
                    if is_error {
                        say(Who::Problem, text.unwrap_or_else(|| "Something went wrong.".into()));
                    }
                }
            }
            Out::Problem { text } if here => {
                if busy.get_untracked() {
                    settle();
                    busy.set(false);
                    say(Who::Problem, text);
                }
            }
            Out::Exit => {
                set_flags(&msg.helper, Some(false), Some(false));
                set_doing(&msg.helper, None);
                if here {
                    settle();
                    busy.set(false);
                    // Questions nobody can answer anymore.
                    items.with_untracked(|v| {
                        for i in v.iter().filter(|i| i.who == Who::Ask) {
                            if i.answer.get_untracked().is_none() {
                                i.answer.set(Some("Not answered".into()));
                            }
                        }
                    });
                }
            }
            _ => {}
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
        let Some(helper) = selected.get_untracked() else { return };
        if text.is_empty() && tray.is_empty() {
            return;
        }
        let pictures = tray.take();
        follow.resume();
        say(Who::You, text.clone());
        if !pictures.is_empty() {
            let shown = pictures.clone();
            items.update(|v| {
                if let Some(last) = v.last_mut() {
                    last.pictures = shown;
                }
            });
        }
        draft.set(String::new());
        busy.set(true);
        set_flags(&helper, Some(true), None);
        if doing.with_untracked(|m| !m.contains_key(&helper)) {
            set_doing(&helper, Some("Thinking it over"));
        }
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("helper_send", &SendArgs { project: pid.get_value(), helper: helper.clone(), text, pictures }).await {
                busy.set(false);
                set_flags(&helper, Some(false), None);
                say(Who::Problem, e);
            }
        });
    };

    let answer = move |request: String, allow: bool, always: bool| {
        let Some(helper) = selected.get_untracked() else { return };
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("helper_answer", &AnswerArgs { project: pid.get_value(), helper, request, allow, always }).await {
                problem.set(Some(e));
            }
        });
    };

    let stop = move |_| {
        let Some(helper) = selected.get_untracked() else { return };
        leptos::task::spawn_local(async move {
            let _ = tauri::call::<_, ()>("helper_stop", &HelperArgs { project: pid.get_value(), helper }).await;
        });
    };

    let hire = move |specialty: Option<String>| {
        hiring.set(false);
        hire_text.set(String::new());
        leptos::task::spawn_local(async move {
            match tauri::call::<_, HelperInfo>("helper_add", &HireArgs { project: pid.get_value(), specialty }).await {
                Ok(h) => {
                    let id = h.id.clone();
                    helpers.update(|l| l.push(h));
                    open_chat(id);
                    panel.set(true);
                }
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let send_home = move |_| {
        let Some(helper) = selected.get_untracked() else { return };
        confirm_home.set(false);
        leptos::task::spawn_local(async move {
            match tauri::call::<_, ()>("helper_remove", &HelperArgs { project: pid.get_value(), helper: helper.clone() }).await {
                Ok(()) => {
                    helpers.update(|l| l.retain(|h| h.id != helper));
                    selected.set(None);
                    items.set(Vec::new());
                    earlier.set(false);
                    panel.set(false);
                    load_helpers(false);
                }
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let choose_folder = move |pick: bool| {
        problem.set(None);
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Option<Project>>("project_folder", &FolderArgs { id: pid.get_value(), pick }).await {
                Ok(Some(p)) => {
                    project.set(p.clone());
                    on_change.run(p);
                    load_helpers(true);
                }
                Ok(None) => {}
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let set_trust = move |trust: &'static str| {
        project.update(|p| p.trust = trust.to_string());
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Project>("project_trust", &TrustArgs { id: pid.get_value(), trust: trust.into() }).await {
                Ok(p) => on_change.run(p),
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let show_folder = move |_| {
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("project_show_folder", &IdArgs { id: pid.get_value() }).await {
                problem.set(Some(e));
            }
        });
    };

    // Talk to a helper: open their conversation beside the system.
    let talk_to = move |helper: String| {
        planet_card.set(None);
        if selected.get_untracked().as_deref() != Some(helper.as_str()) {
            open_chat(helper);
        }
        panel.set(true);
    };

    let on_hit = Callback::new(move |hit: Hit| match hit {
        Hit::Star => {}
        Hit::Ship(id) => talk_to(id),
        Hit::Planet(id) => {
            let helper = system.with_untracked(|s| s.as_ref().and_then(|s| s.planets.iter().find(|p| p.id == id).map(|p| p.helper.clone())));
            match helper {
                Some(h) if helpers.with_untracked(|l| l.iter().any(|x| x.id == h)) => talk_to(h),
                _ => planet_card.set(Some(id)),
            }
        }
        Hit::Rocket(id) => {
            rocket_answered.set(false);
            rocket.set(Some(id));
        }
    });

    let ships = Signal::derive(move || {
        helpers.with(|l| {
            l.iter()
                .map(|h| ShipData {
                    id: h.id.clone(),
                    name: h.name.clone(),
                    hue: h.hue,
                    working: h.working,
                    waiting: h.waiting,
                    specialty: h.specialty.clone(),
                })
                .collect::<Vec<_>>()
        })
    });

    // The user's answer to a helper's idea. Yes sends it back to that helper as a message.
    let answer_rocket = move |yes: bool| {
        let Some(id) = rocket.get_untracked() else { return };
        rocket_answered.set(true);
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Option<(String, String)>>("suggestion_answer", &SuggestionArgs { project: pid.get_value(), id, yes }).await {
                Ok(Some((helper, idea))) => {
                    let text = format!("Yes, let's do your idea: {idea}");
                    set_flags(&helper, Some(true), None);
                    if let Err(e) = tauri::call::<_, ()>("helper_send", &SendArgs { project: pid.get_value(), helper: helper.clone(), text, pictures: Vec::new() }).await {
                        problem.set(Some(e));
                    }
                    // Reload their conversation so the message shows.
                    selected.set(None);
                    talk_to(helper);
                }
                Ok(None) => {}
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let keep_offering = move |on: bool| {
        rocket.set(None);
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("suggestions_offer", &OfferArgs { project: pid.get_value(), on }).await {
                problem.set(Some(e));
            }
        });
    };

    let on_key = move |ev: web_sys::KeyboardEvent| {
        if ev.key() == "Enter" && !ev.shift_key() {
            ev.prevent_default();
            send(draft.get_untracked());
        }
    };

    // Links open in the browser, never inside Arcmin.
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
                !v.last().is_some_and(|i| (i.who == Who::Helper && i.live.get() && !i.text.get().is_empty()) || (i.who == Who::Ask && i.answer.get().is_none()))
            })
    };

    let folder_name = move || {
        project.with(|p| {
            p.folder.as_ref().map(|f| f.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(f).to_string())
        })
    };

    let crew = move || {
        view! {
            <aside class="crew glass">
                <h2>"Helpers"</h2>
                <Show when=move || helpers.with(|l| l.is_empty())>
                    <p class="crew-empty">"Nobody's hired yet."</p>
                </Show>
                <div class="crew-list">
                    <For each=move || helpers.get() key=|h| (h.id.clone(), h.working, h.waiting, h.specialty.clone()) let:h>
                        {
                            let id = h.id.clone();
                            let id2 = h.id.clone();
                            view! {
                                <button
                                    class="crew-member"
                                    class:on=move || selected.get().as_deref() == Some(id.as_str())
                                    on:click=move |_| talk_to(id2.clone())
                                >
                                    <span class="crew-avatar" class:working=h.working style=format!("--hue:{}", h.hue)>
                                        {h.name.chars().next().unwrap_or('?').to_string()}
                                    </span>
                                    <span class="crew-text">
                                        <span class="crew-name">{h.name.clone()}</span>
                                        {
                                            let hid = h.id.clone();
                                            let picking = move || mockups.with(|l| l.iter().any(|s| s.helper == hid && s.state == "picking"));
                                            let picking2 = picking.clone();
                                            let picking3 = picking.clone();
                                            let hid2 = h.id.clone();
                                            let (waiting, working, specialty) = (h.waiting, h.working, h.specialty.clone());
                                            view! {
                                                <span
                                                    class="crew-status"
                                                    class:waiting=waiting
                                                    class:mockups=move || !waiting && picking2()
                                                    class:busy=move || !waiting && !picking3() && working
                                                >
                                                    <span class="status-dot" aria-hidden="true"></span>
                                                    <span class="status-text">{move || if waiting {
                                                        "Needs your OK".to_string()
                                                    } else if picking() {
                                                        "Mockups ready to pick".to_string()
                                                    } else if working {
                                                        doing.with(|m| m.get(&hid2).cloned()).unwrap_or_else(|| "Working\u{2026}".to_string())
                                                    } else {
                                                        specialty.clone().unwrap_or_else(|| "Ready".into())
                                                    }}</span>
                                                </span>
                                            }
                                        }
                                    </span>
                                </button>
                            }
                        }
                    </For>
                </div>
                <button class="crew-add" on:click=move |_| hiring.set(true)>"+ Hire a helper"</button>
            </aside>
        }
    };

    let desk = move || {
        view! {
            <div class="desk glass" class:open=move || panel.get()>
                <header class="desk-head">
                    <div class="desk-title">
                        <h2>{move || helper_name().unwrap_or_default()}</h2>
                        <p>
                            {move || {
                                let id = selected.get()?;
                                let s = helpers.with(|l| l.iter().find(|h| h.id == id).and_then(|h| h.specialty.clone()))?;
                                Some(view! { <span class="desk-specialty">{s}</span> })
                            }}
                            {move || if busy.get() { "Working on it" } else { "Ready when you are" }}
                        </p>
                    </div>
                    <Show when=move || busy.get()>
                        <button class="ghost-button" on:click=stop>"Stop"</button>
                    </Show>
                    <Show
                        when=move || confirm_home.get()
                        fallback=move || view! { <button class="link-button" on:click=move |_| confirm_home.set(true)>"Send home"</button> }
                    >
                        <span class="home-confirm">
                            "Send " {move || helper_name().unwrap_or_default()} " home? Their chat goes too; files stay."
                            <button class="danger small" on:click=send_home>"Send home"</button>
                            <button class="link-button" on:click=move |_| confirm_home.set(false)>"Keep"</button>
                        </span>
                    </Show>
                    <button class="desk-close" aria-label="Close the conversation" title="Back to the solar system" on:click=move |_| panel.set(false)>
                        <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
                            <path d="M6 6l12 12M18 6L6 18" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" />
                        </svg>
                    </button>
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
                    <Show when=move || items.with(|v| v.is_empty()) && !busy.get()>
                        <div class="welcome">
                            <h2>{move || format!("Say hi to {}.", helper_name().unwrap_or_else(|| "your helper".into()))}</h2>
                            <p>"Tell them what to build or change, or pick a place to start."</p>
                            <div class="starters">
                                {STARTERS
                                    .iter()
                                    .map(|(label, prompt)| {
                                        let prompt = prompt.to_string();
                                        view! { <button class="chip" on:click=move |_| send(prompt.clone())>{*label}</button> }
                                    })
                                    .collect_view()}
                            </div>
                        </div>
                    </Show>
                    <Show when=move || earlier.get()>
                        <button class="ghost-button small earlier-messages" on:click=show_earlier>"Show earlier messages"</button>
                    </Show>
                    <For each=move || items.get() key=|item| item.id let:item>
                        {
                            let item_id = item.id;
                            match item.who {
                                Who::You => {
                                    let pictures = item.pictures.clone();
                                    view! {
                                        <div class="bubble you">
                                            <crate::attach::SentPictures urls=pictures />
                                            {move || item.text.get()}
                                        </div>
                                    }
                                    .into_any()
                                }
                                Who::Helper => {
                                    let active = Signal::derive(move || !busy.get() && items.with(|v| v.last().map(|l| l.id)) == Some(item_id));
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
                                                        on_pick=Callback::new(move |a: String| send(a))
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
                                    <div class="tool-chip" title=item.detail.clone().unwrap_or_default()>
                                        <span class="tool-dot"></span>
                                        <span>{move || item.text.get()}</span>
                                        {item.detail.clone().map(|d| view! { <code class="tool-detail">{d}</code> })}
                                    </div>
                                }
                                .into_any(),
                                Who::Ask => {
                                    let request = item.request.clone().unwrap_or_default();
                                    let (r1, r2, r3) = (request.clone(), request.clone(), request);
                                    let can_always = item.can_always;
                                    view! {
                                        <div class="ask-card" class:done=move || item.answer.get().is_some()>
                                            <p class="ask-label"><span class="ask-icon"></span>{move || item.text.get()}</p>
                                            {item.detail.clone().map(|d| view! { <pre class="ask-detail">{d}</pre> })}
                                            {move || match item.answer.get() {
                                                Some(a) => view! { <p class="ask-answer">{a}</p> }.into_any(),
                                                None => {
                                                    let (r1, r2, r3) = (r1.clone(), r2.clone(), r3.clone());
                                                    view! {
                                                        <div class="ask-buttons">
                                                            <button class="primary small" on:click=move |_| answer(r1.clone(), true, false)>"Allow"</button>
                                                            {can_always.then(|| view! {
                                                                <button class="ghost-button" on:click=move |_| answer(r2.clone(), true, true)>"Always allow here"</button>
                                                            })}
                                                            <button class="ghost-button no" on:click=move |_| answer(r3.clone(), false, false)>"No"</button>
                                                        </div>
                                                    }
                                                    .into_any()
                                                }
                                            }}
                                        </div>
                                    }
                                    .into_any()
                                }
                                Who::Note => view! { <div class="note-line">{move || item.text.get()}</div> }.into_any(),
                                Who::Problem => view! { <div class="bubble problem">{move || item.text.get()}</div> }.into_any(),
                            }
                        }
                    </For>
                    <Show when=thinking>
                        <div class="thinking-row">
                            <div class="thinking" aria-hidden="true">
                                <span></span>
                                <span></span>
                                <span></span>
                            </div>
                            {move || {
                                let text = selected
                                    .get()
                                    .and_then(|h| doing.with(|m| m.get(&h).cloned()))
                                    .unwrap_or_else(|| "Working on it".into());
                                view! { <span class="thinking-text" role="status">{text}</span> }
                            }}
                        </div>
                    </Show>
                    {follow.button(list_ref)}
                </div>

                {move || {
                    let helper = selected.get()?;
                    // Only while there's something to pick: settled, skipped or turned-down mockups leave the chat.
                    let list = mockups.with(|l| l.iter().filter(|s| s.helper == helper && s.open()).cloned().collect::<Vec<_>>());
                    (!list.is_empty()).then(|| view! {
                        <div class="mockup-cards">
                            {list
                                .into_iter()
                                .map(|first| {
                                    let id = first.id.clone();
                                    let set = Signal::derive(move || mockups.with(|l| l.iter().find(|s| s.id == id).cloned()).unwrap_or_else(|| first.clone()));
                                    view! {
                                        <crate::mockups::MockupCard
                                            set=set
                                            project=pid.get_value()
                                            on_open=Callback::new(move |id: String| mockup_open.set(Some(id)))
                                            on_setup=Callback::new(move |_: ()| {
                                                if let Some(nav) = nav {
                                                    nav.page.set(crate::Page::ImageStudio);
                                                }
                                            })
                                        />
                                    }
                                })
                                .collect_view()}
                        </div>
                    })
                }}
                <crate::attach::TrayView tray=tray />
                <div
                    class="composer"
                    class:dropping=move || tray.dropping.get()
                    on:dragover=move |ev| tray.drag_over(ev)
                    on:dragleave=move |_| tray.dropping.set(false)
                    on:drop=move |ev| tray.drop(ev)
                >
                    <crate::attach::AttachButton tray=tray />
                    <crate::jobs::JobsButton project=pid helper=selected.into() busy=busy.into() problem=problem />
                    <textarea
                        node_ref=input_ref
                        rows="1"
                        on:paste=move |ev| tray.paste(ev)
                        placeholder=move || {
                            let name = helper_name().unwrap_or_else(|| "your helper".into());
                            if busy.get() { format!("Message {name}\u{2026} they'll answer as they work") } else { format!("Message {name}\u{2026}") }
                        }
                        prop:value=move || draft.get()
                        on:input:target=move |ev| draft.set(ev.target().value())
                        on:keydown=on_key
                    ></textarea>
                    <button
                        class="send"
                        disabled=move || (draft.with(|d| d.trim().is_empty()) && tray.is_empty()) || selected.get().is_none()
                        on:click=move |_| send(draft.get_untracked())
                        aria-label="Send"
                    >
                        <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
                            <path d="M4 12h13M12 5l7 7-7 7" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" />
                        </svg>
                    </button>
                </div>
            </div>
        }
    };

    let folder_setup = move || {
        view! {
            <div class="folder-setup glass">
                <h2>{move || format!("Where should {} live?", project.with(|p| p.name.clone()))}</h2>
                <p>"Helpers keep everything they make in one folder on your computer."</p>
                <div class="methods">
                    <button class="choice method" on:click=move |_| choose_folder(false)>
                        <span class="method-icon planet"></span>
                        <span class="choice-text">
                            <span class="choice-label">"Make a new folder for it"</span>
                            <span class="choice-detail">"In Documents, Arcmin Projects"</span>
                        </span>
                    </button>
                    <button class="choice method" on:click=move |_| choose_folder(true)>
                        <span class="method-icon key"></span>
                        <span class="choice-text">
                            <span class="choice-label">"Use a folder I already have"</span>
                            <span class="choice-detail">"For a project you've started before"</span>
                        </span>
                    </button>
                </div>
            </div>
        }
    };

    let hud = move || {
        view! {
            <div class="hud glass">
                {move || system.get().map(|s| {
                    view! {
                        <p class="hud-star" title=star_detail(&s.star)>{star_title(&s.star)}</p>
                        <p class="hud-detail">{star_detail(&s.star)}</p>
                        <div class="hud-row" title="One orbit for every finished stretch of work">
                            <span>"Age"</span>
                            <strong>{format!("{} {}", s.orbits, if s.orbits == 1 { "orbit" } else { "orbits" })}</strong>
                        </div>
                        <div class="hud-row" title="Every planet is one piece of work">
                            <span>"Planets"</span>
                            <strong>{format!("{} of {} finished", s.planets.iter().filter(|p| p.done).count(), s.planets.len())}</strong>
                        </div>
                    }
                })}
            </div>
        }
    };

    let hire_card = move || {
        view! {
            <Show when=move || hiring.get()>
                <div class="rocket-card hire-card glass">
                    <p class="rocket-from"><span class="hire-badge">"+"</span>"Hire a helper"</p>
                    <p class="rocket-idea">"What should they specialize in?"</p>
                    <div class="hire-options">
                        {move || {
                            specialties(&project.with(|p| p.kind.clone()))
                                .iter()
                                .map(|&(label, detail)| {
                                    view! {
                                        <button class="chip hire-option" title=detail on:click=move |_| hire(Some(label.to_string()))>
                                            {label}
                                        </button>
                                    }
                                })
                                .collect_view()
                        }}
                    </div>
                    <form
                        class="hire-own"
                        on:submit=move |ev: web_sys::SubmitEvent| {
                            ev.prevent_default();
                            let t = hire_text.get_untracked();
                            if !t.trim().is_empty() {
                                hire(Some(t));
                            }
                        }
                    >
                        <input
                            placeholder="Or type your own, like \u{201c}level design\u{201d}"
                            prop:value=move || hire_text.get()
                            on:input:target=move |ev| hire_text.set(ev.target().value())
                        />
                        <button class="primary small" type="submit" disabled=move || hire_text.with(|t| t.trim().is_empty())>"Hire"</button>
                    </form>
                    <div class="ask-buttons">
                        <button class="link-button" on:click=move |_| hire(None)>"Hire without a specialty"</button>
                        <Show when=move || helpers.with(|l| !l.is_empty())>
                            <button class="link-button" on:click=move |_| hiring.set(false)>"Cancel"</button>
                        </Show>
                    </div>
                </div>
            </Show>
        }
    };

    let rocket_card = move || {
        view! {
            <Show when=move || rocket.get().is_some()>
                {move || {
                    let id = rocket.get()?;
                    let sug = system.with(|s| s.as_ref().and_then(|s| s.suggestions.iter().find(|x| x.id == id).cloned()))?;
                    Some(view! {
                        <div class="rocket-card glass">
                            <p class="rocket-from">
                                <span class="rocket-badge">"?"</span>
                                {format!("{} has an idea", sug.builder)}
                                <button class="card-close" aria-label="Decide later" title="Decide later" on:click=move |_| rocket.set(None)>"\u{d7}"</button>
                            </p>
                            <p class="rocket-idea">{sug.idea.clone()}</p>
                            {sug.why.clone().map(|w| view! { <p class="rocket-why">{w}</p> })}
                            <Show
                                when=move || rocket_answered.get()
                                fallback=move || view! {
                                    <div class="ask-buttons">
                                        <button class="primary small" on:click=move |_| answer_rocket(true)>"Let's do it"</button>
                                        <button class="ghost-button" on:click=move |_| answer_rocket(false)>"No thanks"</button>
                                    </div>
                                }
                            >
                                <p class="rocket-question">"Keep offering suggestions?"</p>
                                <div class="ask-buttons">
                                    <button class="primary small" on:click=move |_| keep_offering(true)>"Yes, keep them coming"</button>
                                    <button class="ghost-button" on:click=move |_| keep_offering(false)>"No more for now"</button>
                                </div>
                            </Show>
                        </div>
                    })
                }}
            </Show>
        }
    };

    // Memory saver: the project as a plain list, in place of the drawn solar system.
    let hide_system = use_context::<crate::settings::Saver>().map(|s| s.hide_system);
    let system_hidden = move || hide_system.is_some_and(|h| h.get());
    let plain_list = move || {
        view! {
            <div class="plain-system glass">
                {move || {
                    let ideas: Vec<_> = system.with(|s| s.as_ref().map(|s| s.suggestions.iter().filter(|x| x.state == "open").cloned().collect()).unwrap_or_default());
                    (!ideas.is_empty()).then(|| view! {
                        <h2>"Ideas waiting for you"</h2>
                        <div class="plain-rows">
                            {ideas
                                .into_iter()
                                .map(|sug| {
                                    let id = sug.id.clone();
                                    view! {
                                        <button class="plain-row" on:click=move |_| on_hit.run(Hit::Rocket(id.clone()))>
                                            <span class="rocket-badge">"?"</span>
                                            <span class="plain-text">
                                                <strong>{format!("An idea from {}", sug.builder)}</strong>
                                                <span>{sug.idea.clone()}</span>
                                            </span>
                                        </button>
                                    }
                                })
                                .collect_view()}
                        </div>
                    })
                }}
                <h2>"Planets"</h2>
                <div class="plain-rows">
                    {move || {
                        system
                            .with(|s| s.as_ref().map(|s| s.planets.clone()).unwrap_or_default())
                            .into_iter()
                            .map(|p| {
                                let id = p.id.clone();
                                view! {
                                    <button class="plain-row" on:click=move |_| on_hit.run(Hit::Planet(id.clone()))>
                                        <span class="planet-swatch" style=format!("background:{}", p.color)></span>
                                        <span class="plain-text">
                                            <strong>{p.name.clone()}</strong>
                                            <span>{p.feature.clone()}</span>
                                        </span>
                                        <span class="plain-state" class:done=p.done>
                                            {if p.done { format!("Finished by {}", p.builder) } else { format!("{} is building it", p.builder) }}
                                        </span>
                                    </button>
                                }
                            })
                            .collect_view()
                    }}
                </div>
                <p class="plain-note">"The solar system is hidden to save memory. You can bring it back in Settings, under Memory."</p>
            </div>
        }
    };

    let planet_info = move || {
        view! {
            {move || {
                let id = planet_card.get()?;
                let p = system.with(|s| s.as_ref().and_then(|s| s.planets.iter().find(|p| p.id == id).cloned()))?;
                Some(view! {
                    <div class="rocket-card planet-card glass">
                        <p class="rocket-from"><span class="planet-swatch" style=format!("background:{}", p.color)></span>{p.name.clone()}</p>
                        <p class="rocket-idea">{p.feature.clone()}</p>
                        {p.summary.clone().map(|w| view! { <p class="rocket-why">{w}</p> })}
                        <p class="rocket-why">{format!("Built by {}, who has gone home.", p.builder)}</p>
                        <div class="ask-buttons">
                            <button class="ghost-button" on:click=move |_| planet_card.set(None)>"Close"</button>
                        </div>
                    </div>
                })
            }}
        }
    };

    view! {
        <section class="workshop">
            <header class="workshop-head">
                <button class="back" on:click=move |_| on_back.run(())>
                    <span class="back-arrow"></span>
                    "Projects"
                </button>
                <div class="workshop-title">
                    <h1>{move || project.with(|p| p.name.clone())}</h1>
                    <p>
                        {move || project.with(|p| kind_label(&p.kind))}
                        {move || folder_name().map(|f| view! {
                            " \u{b7} "
                            <button class="folder-chip" title="Show in your files" on:click=show_folder>{f}</button>
                        })}
                    </p>
                </div>
                <Show when=move || project.with(|p| p.folder.is_some())>
                    <div class="trust" role="radiogroup" aria-label="How much helpers may do without asking">
                        {TRUST
                            .iter()
                            .map(|&(key, label, detail)| {
                                view! {
                                    <button
                                        class="trust-option"
                                        class:on=move || project.with(|p| p.trust == key)
                                        title=detail
                                        on:click=move |_| set_trust(key)
                                    >
                                        {label}
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>
                </Show>
            </header>
            <Show when=move || problem.get().is_some()>
                <p class="problem-line" on:click=move |_| problem.set(None)>{move || problem.get().unwrap_or_default()}</p>
            </Show>
            <Show when=move || project.with(|p| p.folder.is_some()) fallback=folder_setup>
                <div class="space">
                    <Show when=move || !system_hidden() fallback=plain_list>
                        <SolarSystem
                            system=system
                            ships=ships
                            hue=Signal::derive(move || project.with(|p| p.hue))
                            panel_open=panel
                            selected=selected
                            reset=fit_view
                            on_hit=on_hit
                        />
                    </Show>
                    {hud}
                    {crew}
                    {rocket_card}
                    {planet_info}
                    {hire_card}
                    <Show when=move || system.with(|s| s.as_ref().is_some_and(|s| s.planets.is_empty()))>
                        <p class="space-empty" class:plain=system_hidden>
                            {move || if helpers.with(|l| l.is_empty()) {
                                "Hire a helper to get started. Each one claims a feature as a planet and designs it themselves."
                            } else {
                                "No planets yet. When a helper starts on a feature, they claim it as a planet and design it themselves."
                            }}
                        </p>
                    </Show>
                    <div class="space-tools">
                        <Show when=move || !system_hidden()>
                            <span>"Scroll to zoom · drag to move · double-click a planet to follow it"</span>
                            <button class="ghost-button small" on:click=move |_| fit_view.update(|n| *n += 1)>"Show everything"</button>
                        </Show>
                        <Show when=move || !panel.get() && selected.get().is_some()>
                            <button class="primary small" on:click=move |_| panel.set(true)>"Open chat"</button>
                        </Show>
                    </div>
                    {desk}
                    {move || mockup_open.get().map(|id| {
                        let set = Signal::derive(move || mockups.with(|l| l.iter().find(|s| s.id == id).cloned()));
                        view! {
                            <leptos::portal::Portal>
                                <crate::mockups::MockupPage set=set project=pid.get_value() on_close=Callback::new(move |_: ()| mockup_open.set(None)) />
                            </leptos::portal::Portal>
                        }
                    })}
                </div>
            </Show>
        </section>
    }
}
