//! Settings: what people change, as clickable choices. Every change saves right away.

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use crate::images;
use crate::tauri;
use crate::welcome::Profile;
use crate::{Nav, Page};

#[derive(Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Settings {
    pub helper_model: String,
    pub helper_effort: String,
    pub kepler_model: String,
    pub kepler_effort: String,
    pub default_trust: String,
    pub suggestions: bool,
    pub own_connectors: bool,
    pub motion: String,
    pub projects_folder: Option<String>,
    #[serde(default)]
    pub compact_at: String,
    #[serde(default)]
    pub fresh_planets: bool,
    #[serde(default)]
    pub projects_folder_shown: String,
    #[serde(default)]
    pub kepler_trust: String,
    #[serde(default)]
    pub output_style: String,
    #[serde(default)]
    pub fast: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub extra_folders: Vec<String>,
    #[serde(default)]
    pub chat_history: u32,
    #[serde(default)]
    pub hide_system: bool,
    #[serde(default)]
    pub still_sky: bool,
    #[serde(default)]
    pub quick_unload: bool,
}

impl Settings {
    /// Whether every memory saver this computer can use is on.
    fn saving_memory(&self) -> bool {
        self.hide_system && self.still_sky && (self.quick_unload || !tauri::has_image_studio())
    }
}

/// The memory savers the rest of the app follows as soon as they change.
#[derive(Clone, Copy)]
pub struct Saver {
    pub hide_system: RwSignal<bool>,
    pub still_sky: RwSignal<bool>,
}

impl Saver {
    pub fn new() -> Saver {
        Saver { hide_system: RwSignal::new(false), still_sky: RwSignal::new(false) }
    }

    fn follow(&self, s: &Settings) {
        if self.hide_system.get_untracked() != s.hide_system {
            self.hide_system.set(s.hide_system);
        }
        if self.still_sky.get_untracked() != s.still_sky {
            self.still_sky.set(s.still_sky);
        }
    }
}

#[derive(Serialize)]
struct SetArgs<'a> {
    settings: &'a Settings,
}

/// Let the page follow the motion choice.
pub fn apply_motion(less: bool) {
    if let Some(root) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.document_element()) {
        let _ = root.class_list().toggle_with_force("less-motion", less);
    }
}

/// Load the settings, then let the app follow the motion choice and the memory savers.
pub fn load_look() {
    let saver = use_context::<Saver>();
    leptos::task::spawn_local(async move {
        if let Ok(s) = tauri::call::<_, Settings>("settings_get", &()).await {
            apply_motion(s.motion == "less");
            if let Some(saver) = saver {
                saver.follow(&s);
            }
        }
    });
}

/// A Claude model to pick, from the list Claude Code gives (so new ones appear by themselves).
#[derive(Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Model {
    pub value: String,
    pub name: String,
    pub about: String,
    /// Follows the newest version on its own.
    #[serde(default)]
    pub follows: bool,
    #[serde(default)]
    pub older: bool,
}

const EFFORTS: [(&str, &str, &str); 6] = [
    ("default", "Claude's pick", "The usual amount of thinking"),
    ("low", "Quick", "Answers fast and thinks briefly"),
    ("medium", "Normal", "A steady balance of speed and care"),
    ("high", "Careful", "Thinks things through before acting"),
    ("xhigh", "Thorough", "Extra care for tricky work"),
    ("max", "Deepest", "Thinks as long as it needs. Slowest, and uses the most"),
];

const TRUST: [(&str, &str, &str); 3] = [
    ("ask", "Ask me first", "Helpers ask before changing files or running commands"),
    ("edits", "Edit freely", "Helpers change files on their own and ask before running commands"),
    ("auto", "Auto", "Helpers decide for themselves what's safe, and ask only about risky steps"),
];

const COMPACT: [(&str, &str, &str); 5] = [
    ("200k", "200k", "Keeps chats light and quick. A good balance"),
    ("400k", "400k", "Condenses once a chat gets long"),
    ("600k", "600k", "Keeps more of the chat word for word before condensing"),
    ("800k", "800k", "Condenses rarely. Long chats use more of your limits"),
    ("auto", "Claude's pick", "Whatever Claude Code would do on its own"),
];

const FRESH: [(&str, &str, &str); 2] = [
    ("on", "Fresh chat", "After a planet, a long chat starts over from the helper's own notes. Made to use less of your limits"),
    ("off", "Same chat", "Helpers keep one long chat going from planet to planet"),
];

const STYLES: [(&str, &str, &str); 3] = [
    ("default", "Just the work", "Short updates about what they did"),
    ("Explanatory", "Explain as they go", "They add short notes on why they built things the way they did"),
    ("Learning", "Teach me", "They explain as they go and leave small parts for you to try yourself"),
];

const SPEED: [(&str, &str, &str); 2] = [
    ("off", "Normal", "The usual speed"),
    ("on", "Fast", "Quicker answers on the brains that have a fast mode, but it uses your Claude limits faster"),
];

const HISTORY: [(&str, &str, &str); 6] = [
    ("0", "None", "Past chats aren't kept. Picking this deletes the ones saved so far"),
    ("5", "5", "Keeps your last 5 chats with Kepler"),
    ("10", "10", "Keeps your last 10 chats with Kepler"),
    ("25", "25", "Keeps your last 25 chats with Kepler"),
    ("50", "50", "Keeps your last 50 chats with Kepler"),
    ("100", "100", "Keeps your last 100 chats with Kepler"),
];

const ON_OFF: [(&str, &str, &str); 2] = [("on", "On", ""), ("off", "Off", "")];

const SAVER: [(&str, &str, &str); 2] = [
    ("on", "On", "Every memory saver below is on"),
    ("off", "Off", "Turn it on to switch on every memory saver below. You can still change each one"),
];

const SHOW_SYSTEM: [(&str, &str, &str); 2] = [
    ("off", "Show it", "Each project is drawn as a moving solar system"),
    ("on", "Hide it", "Projects show a plain list of planets and ideas instead. Helpers work the same"),
];

const SKY: [(&str, &str, &str); 2] = [
    ("off", "Moving", "The aurora, nebula and stars drift behind every screen"),
    ("on", "Still", "A plain dark background, with nothing drawn behind your screens"),
];

const UNLOAD: [(&str, &str, &str); 2] = [
    ("off", "Keep it ready", "Stays loaded for 5 minutes after a picture, so the next one starts quickly"),
    ("on", "Let it go", "Frees its memory about half a minute after a picture. The next picture takes longer to start"),
];

/// A row of choices, with a line under it explaining the one picked.
#[component]
fn Choice(label: &'static str, options: &'static [(&'static str, &'static str, &'static str)], value: Signal<String>, on_pick: Callback<String>) -> impl IntoView {
    let hint = move || {
        let v = value.get();
        options.iter().find(|o| o.0 == v).map(|o| o.2).unwrap_or("")
    };
    view! {
        <div class="setting">
            <p class="setting-label">{label}</p>
            <div class="setting-options">
                {options
                    .iter()
                    .map(|&(key, name, _)| {
                        view! {
                            <button class="setting-option" class:active=move || value.get() == key on:click=move |_| on_pick.run(key.to_string())>
                                {name}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <Show when=move || !hint().is_empty()>
                <p class="setting-hint">{hint}</p>
            </Show>
        </div>
    }
}

/// The brain picker: a dropdown of the Claude models on offer, newest first, with earlier
/// versions tucked under "Older versions".
#[component]
fn Brain(models: RwSignal<Vec<Model>>, value: Signal<String>, on_pick: Callback<String>) -> impl IntoView {
    let open = RwSignal::new(false);
    let older = RwSignal::new(false);
    let current = move || {
        let v = value.get();
        models.with(|l| l.iter().find(|m| m.value == v).cloned())
    };
    let shown = move || current().map(|m| m.name).unwrap_or_else(|| value.get());
    let hint = move || current().map(|m| m.about).unwrap_or_else(|| "Claude doesn't list this version any more. Pick another".to_string());
    let has_older = move || models.with(|l| l.iter().any(|m| m.older));
    let toggle = move |_| {
        // Opening on an older version shows it straight away.
        older.set(current().is_some_and(|m| m.older));
        open.update(|o| *o = !*o);
    };
    let row = move |m: Model| {
        let (key, picked) = (m.value.clone(), m.value.clone());
        let tag = match (m.value == "default", m.follows) {
            (true, _) => Some("Automatic"),
            (false, true) => Some("Newest"),
            _ => None,
        };
        view! {
            <button
                class="brain-row"
                class:active=move || value.get() == key
                on:click=move |_| {
                    open.set(false);
                    on_pick.run(picked.clone());
                }
            >
                <span class="brain-name">{m.name}{tag.map(|t| view! { <span class="brain-tag">{t}</span> })}</span>
                <span class="brain-about">{m.about}</span>
            </button>
        }
    };
    view! {
        <div class="setting">
            <p class="setting-label">"Brain"</p>
            <button class="brain-button" class:open=move || open.get() aria-expanded=move || open.get().to_string() on:click=toggle>
                <span>{shown}</span>
                <span class="brain-chevron"></span>
            </button>
            <Show when=move || open.get() fallback=move || view! { <p class="setting-hint">{hint}</p> }>
                <div class="brain-menu">
                    <For each=move || models.get().into_iter().filter(|m| !m.older) key=|m| (m.value.clone(), m.name.clone(), m.about.clone()) children=row />
                    <Show when=has_older>
                        <button class="brain-more" class:open=move || older.get() on:click=move |_| older.update(|o| *o = !*o)>
                            {move || if older.get() { "Hide older versions" } else { "Show older versions" }}
                            <span class="brain-chevron"></span>
                        </button>
                        <Show when=move || older.get()>
                            <For each=move || models.get().into_iter().filter(|m| m.older) key=|m| (m.value.clone(), m.name.clone()) children=row />
                        </Show>
                    </Show>
                </div>
            </Show>
        </div>
    }
}

#[component]
pub fn SettingsPage(profile: Profile, on_sign_out: Callback<()>) -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav");
    let settings = RwSignal::new(None::<Settings>);
    let saved = RwSignal::new(0u32);
    let problem = RwSignal::new(None::<String>);
    let studio = RwSignal::new(None::<images::Status>);
    let version = RwSignal::new(String::new());
    leptos::task::spawn_local(async move {
        if let Ok(v) = tauri::call::<_, String>("app_version", &()).await {
            version.try_set(v);
        }
    });
    let confirm_remove = RwSignal::new(false);
    let saver = use_context::<Saver>();

    leptos::task::spawn_local(async move {
        if let Ok(s) = tauri::call::<_, Settings>("settings_get", &()).await {
            settings.set(Some(s));
        }
    });
    // The models on offer: the saved list at once, then a fresh one straight from Claude Code.
    let models = RwSignal::new(Vec::<Model>::new());
    leptos::task::spawn_local(async move {
        if let Ok(list) = tauri::call::<_, Vec<Model>>("models_list", &()).await {
            models.try_set(list);
        }
        if let Ok(list) = tauri::call::<_, Vec<Model>>("models_refresh", &()).await {
            models.try_set(list);
            // A version Claude stopped offering was moved to its newest one: show that.
            if let Ok(s) = tauri::call::<_, Settings>("settings_get", &()).await {
                settings.try_update(|now| {
                    if let Some(now) = now {
                        now.helper_model = s.helper_model;
                        now.kepler_model = s.kepler_model;
                    }
                });
            }
        }
    });
    let load_studio = move || {
        if !tauri::has_image_studio() {
            return;
        }
        leptos::task::spawn_local(async move {
            if let Ok(s) = tauri::call::<_, images::Status>("images_status", &()).await {
                studio.set(Some(s));
            }
        });
    };
    load_studio();

    let save = move |change: Box<dyn FnOnce(&mut Settings)>| {
        let Some(mut next) = settings.get_untracked() else { return };
        change(&mut next);
        settings.set(Some(next.clone()));
        apply_motion(next.motion == "less");
        if let Some(saver) = saver {
            saver.follow(&next);
        }
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Settings>("settings_set", &SetArgs { settings: &next }).await {
                Ok(s) => {
                    settings.set(Some(s));
                    problem.set(None);
                    saved.update(|n| *n += 1);
                }
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let field = move |get: fn(&Settings) -> String| Signal::derive(move || settings.with(|s| s.as_ref().map(get).unwrap_or_default()));
    let pick = move |set: fn(&mut Settings, String)| Callback::new(move |v: String| save(Box::new(move |s| set(s, v))));
    let yes_no = |b: bool| if b { "on".to_string() } else { "off".to_string() };

    let pick_folder = move || {
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Option<Settings>>("settings_pick_projects_folder", &()).await {
                Ok(Some(s)) => {
                    settings.set(Some(s));
                    saved.update(|n| *n += 1);
                }
                Ok(None) => {}
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let remove_model = move || {
        leptos::task::spawn_local(async move {
            match tauri::call::<_, ()>("images_remove_model", &()).await {
                Ok(()) => confirm_remove.set(false),
                Err(e) => problem.set(Some(e)),
            }
            load_studio();
        });
    };

    let add_folder = move || {
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Option<Settings>>("settings_add_folder", &()).await {
                Ok(Some(s)) => {
                    settings.set(Some(s));
                    saved.update(|n| *n += 1);
                }
                Ok(None) => {}
                Err(e) => problem.set(Some(e)),
            }
        });
    };
    let kepler_fresh = RwSignal::new(false);
    let start_kepler_fresh = move || {
        leptos::task::spawn_local(async move {
            match tauri::call::<_, ()>("kepler_reset", &()).await {
                Ok(()) => kepler_fresh.set(true),
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let claude_line = match profile.claude.as_str() {
        "own" => "Uses its own Claude sign-in",
        _ => "Uses the Claude account signed in on this computer",
    };

    view! {
        <section class="settings-page">
            <header class="settings-head">
                <h1>"Settings"</h1>
                <p>
                    "Changes save as you go."
                    {move || (saved.get() > 0).then(|| view! { <span class="saved-pop" data-n=saved.get().to_string()>"Saved"</span> })}
                </p>
            </header>
            {move || problem.get().map(|p| view! { <p class="studio-problem">{p}</p> })}
            <Show when=move || settings.with(|s| s.is_some())>
                <div class="settings-grid">
                    <div class="settings-card glass">
                        <h2>"Helpers"</h2>
                        <p class="settings-sub">"The crew that builds inside your projects."</p>
                        <Brain models=models value=field(|s| s.helper_model.clone()) on_pick=pick(|s, v| s.helper_model = v) />
                        <Choice label="Effort" options=&EFFORTS value=field(|s| s.helper_effort.clone()) on_pick=pick(|s, v| s.helper_effort = v) />
                        <Choice
                            label="Condense chat history at (tokens)"
                            options=&COMPACT
                            value=field(|s| s.compact_at.clone())
                            on_pick=pick(|s, v| s.compact_at = v)
                        />
                        <Choice
                            label="After finishing a planet"
                            options=&FRESH
                            value=Signal::derive(move || settings.with(|s| s.as_ref().map(|s| yes_no(s.fresh_planets)).unwrap_or_default()))
                            on_pick=pick(|s, v| s.fresh_planets = v == "on")
                        />
                        <Choice label="How they talk" options=&STYLES value=field(|s| s.output_style.clone()) on_pick=pick(|s, v| s.output_style = v) />
                        <Choice label="New projects start with" options=&TRUST value=field(|s| s.default_trust.clone()) on_pick=pick(|s, v| s.default_trust = v) />
                        <Choice
                            label="Idea rockets in new projects"
                            options=&ON_OFF
                            value=Signal::derive(move || settings.with(|s| s.as_ref().map(|s| yes_no(s.suggestions)).unwrap_or_default()))
                            on_pick=pick(|s, v| s.suggestions = v == "on")
                        />
                    </div>
                    <div class="settings-card glass">
                        <h2>"Kepler"</h2>
                        <p class="settings-sub">"Your guide on the Dashboard Manager, who plans and sets up projects."</p>
                        <Brain models=models value=field(|s| s.kepler_model.clone()) on_pick=pick(|s, v| s.kepler_model = v) />
                        <Choice label="Effort" options=&EFFORTS value=field(|s| s.kepler_effort.clone()) on_pick=pick(|s, v| s.kepler_effort = v) />
                        <div class="setting">
                            <p class="setting-label">"Your Claude add-ons"</p>
                            <p class="setting-hint">"Let Kepler and helpers use the connectors set up in your own Claude, like Roblox Studio or a docs service."</p>
                            <div class="setting-options">
                                {[("on", "Use them"), ("off", "Leave them out")]
                                    .into_iter()
                                    .map(|(key, name)| {
                                        view! {
                                            <button
                                                class="setting-option"
                                                class:active=move || settings.with(|s| s.as_ref().map(|s| yes_no(s.own_connectors)).unwrap_or_default()) == key
                                                on:click=move |_| save(Box::new(move |s| s.own_connectors = key == "on"))
                                            >
                                                {name}
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        </div>
                        <Choice
                            label="Past chats to keep"
                            options=&HISTORY
                            value=field(|s| s.chat_history.to_string())
                            on_pick=pick(|s, v| s.chat_history = v.parse().unwrap_or(10))
                        />
                        <p class="setting-hint setting-warning">
                            "Kepler's chat starts empty each time you open Arcmin, and the last one moves to Past chats beside it. The more chats you keep, the more space they can take on your computer."
                        </p>
                        <div class="setting">
                            <p class="setting-label">"Fresh start"</p>
                            <p class="setting-hint">"Kepler forgets your chat so far. Your projects stay as they are."</p>
                            <div class="setting-options">
                                <button class="setting-option" on:click=move |_| start_kepler_fresh()>"Start a fresh conversation"</button>
                            </div>
                            <Show when=move || kepler_fresh.get()>
                                <p class="setting-hint">"Done. Kepler starts fresh with your next message."</p>
                            </Show>
                        </div>
                    </div>
                    <div class="settings-card glass">
                        <h2>"Kepler and helpers"</h2>
                        <p class="settings-sub">"These apply to every chat."</p>
                        <Choice
                            label="Speed"
                            options=&SPEED
                            value=Signal::derive(move || settings.with(|s| s.as_ref().map(|s| yes_no(s.fast)).unwrap_or_default()))
                            on_pick=pick(|s, v| s.fast = v == "on")
                        />
                        <div class="setting">
                            <label class="setting-label" for="settings-notes">"Notes they always read"</label>
                            <p class="setting-hint">"Things they should always know, like your style or the tools you like."</p>
                            <textarea
                                id="settings-notes"
                                class="settings-notes"
                                rows="4"
                                maxlength="4000"
                                placeholder="For example: I make Roblox games. Keep the art chunky and colorful."
                                prop:value=move || settings.with(|s| s.as_ref().map(|s| s.notes.clone()).unwrap_or_default())
                                on:change:target=move |ev| {
                                    let text = ev.target().value();
                                    save(Box::new(move |s| s.notes = text));
                                }
                            ></textarea>
                        </div>
                        <div class="setting">
                            <p class="setting-label">"Folders they can also use"</p>
                            <p class="setting-hint">"Besides each project's own folder, like a folder of shared art or code."</p>
                            {move || settings.with(|s| s.as_ref().map(|s| s.extra_folders.clone()).unwrap_or_default())
                                .into_iter()
                                .map(|folder| {
                                    let gone = folder.clone();
                                    view! {
                                        <div class="extra-folder">
                                            <span class="setting-path">{folder}</span>
                                            <button
                                                class="link-button"
                                                on:click=move |_| {
                                                    let gone = gone.clone();
                                                    save(Box::new(move |s| s.extra_folders.retain(|f| *f != gone)));
                                                }
                                            >
                                                "Remove"
                                            </button>
                                        </div>
                                    }
                                })
                                .collect_view()}
                            <div class="setting-options">
                                <button class="setting-option" on:click=move |_| add_folder()>"Add a folder…"</button>
                            </div>
                        </div>
                    </div>
                    <div class="settings-card glass">
                        <h2>"Projects"</h2>
                        <div class="setting">
                            <p class="setting-label">"New project folders go in"</p>
                            <p class="setting-path">{move || settings.with(|s| s.as_ref().map(|s| s.projects_folder_shown.clone()).unwrap_or_default())}</p>
                            <div class="setting-options">
                                <button class="setting-option" on:click=move |_| pick_folder()>"Change…"</button>
                                <Show when=move || settings.with(|s| s.as_ref().and_then(|s| s.projects_folder.clone()).is_some())>
                                    <button class="setting-option" on:click=move |_| save(Box::new(|s| s.projects_folder = None))>"Use Documents again"</button>
                                </Show>
                            </div>
                        </div>
                        <h2 class="settings-gap">"Look and feel"</h2>
                        <Choice
                            label="Motion"
                            options=&[("full", "Full", "Everything drifts, glows and glides"), ("less", "Less", "Calmer screens with fewer moving parts")]
                            value=field(|s| s.motion.clone())
                            on_pick=pick(|s, v| s.motion = v)
                        />
                    </div>
                    <div class="settings-card glass">
                        <h2>"Memory"</h2>
                        <p class="settings-sub">"For when Arcmin should use less of your computer's memory."</p>
                        <Choice
                            label="Memory Saver"
                            options=&SAVER
                            value=Signal::derive(move || settings.with(|s| s.as_ref().map(|s| yes_no(s.saving_memory())).unwrap_or_default()))
                            on_pick=pick(|s, v| {
                                let on = v == "on";
                                s.hide_system = on;
                                s.still_sky = on;
                                s.quick_unload = on;
                            })
                        />
                        <Choice
                            label="Solar system"
                            options=&SHOW_SYSTEM
                            value=Signal::derive(move || settings.with(|s| s.as_ref().map(|s| yes_no(s.hide_system)).unwrap_or_default()))
                            on_pick=pick(|s, v| s.hide_system = v == "on")
                        />
                        <Choice
                            label="Background"
                            options=&SKY
                            value=Signal::derive(move || settings.with(|s| s.as_ref().map(|s| yes_no(s.still_sky)).unwrap_or_default()))
                            on_pick=pick(|s, v| s.still_sky = v == "on")
                        />
                        {tauri::has_image_studio().then(|| view! {
                            <Choice
                                label="Picture maker after a picture"
                                options=&UNLOAD
                                value=Signal::derive(move || settings.with(|s| s.as_ref().map(|s| yes_no(s.quick_unload)).unwrap_or_default()))
                                on_pick=pick(|s, v| s.quick_unload = v == "on")
                            />
                        })}
                    </div>
                    <div class="settings-card glass">
                        {tauri::has_image_studio().then(|| view! { <h2>"Image Studio"</h2> })}
                        {move || studio.get().map(|st| {
                            let line = if st.ready {
                                format!("Downloaded and ready · {:.1} GB on this computer", st.total / 1e9)
                            } else if st.have > 0.0 {
                                format!("Partly downloaded · {:.1} of {:.1} GB", st.have / 1e9, st.total / 1e9)
                            } else {
                                format!("Not downloaded yet · needs {:.1} GB", st.total / 1e9)
                            };
                            let has_files = st.have > 0.0;
                            view! {
                                <p class="settings-sub">{line}</p>
                                <div class="setting-options">
                                    <button class="setting-option" on:click=move |_| nav.page.set(Page::ImageStudio)>"Open Image Studio"</button>
                                    <button class="setting-option" on:click=move |_| images::show_folder()>"Open the pictures folder"</button>
                                    {has_files.then(|| view! {
                                        <button class="setting-option" on:click=move |_| confirm_remove.set(true)>"Remove the picture model"</button>
                                    })}
                                </div>
                                <Show when=move || confirm_remove.get()>
                                    <div class="lightbox-confirm">
                                        <span>"Remove the picture model? Your pictures stay. You can download it again later."</span>
                                        <button class="danger-button" on:click=move |_| remove_model()>"Remove"</button>
                                        <button class="link-button" on:click=move |_| confirm_remove.set(false)>"Keep it"</button>
                                    </div>
                                </Show>
                            }
                        })}
                        <h2 class="settings-gap">"Account"</h2>
                        <p class="settings-name">{format!("{} {}", profile.first, profile.last)}</p>
                        <p class="settings-sub">{profile.email.clone()}</p>
                        <p class="settings-sub">{claude_line}</p>
                        <div class="setting-options">
                            <button class="setting-option" on:click=move |_| on_sign_out.run(())>"Sign out"</button>
                        </div>
                        <p class="settings-about">"Arcmin " {move || version.get()} " · open source under the MIT license"</p>
                    </div>
                </div>
            </Show>
        </section>
    }
}
