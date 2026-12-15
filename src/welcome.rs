//! Signing in: a greeting that fits the time of day (and a joke), one-click sign-in for
//! remembered profiles, and connecting the profile's Claude.

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use crate::tauri;

#[derive(Deserialize, Clone, PartialEq)]
pub struct Profile {
    pub id: String,
    pub first: String,
    pub last: String,
    pub email: String,
    pub phone: String,
    #[serde(default)]
    pub remember: bool,
    /// "none", "shared" or "own".
    pub claude: String,
}

impl Profile {
    pub fn initials(&self) -> String {
        self.first.chars().take(1).chain(self.last.chars().take(1)).collect::<String>().to_uppercase()
    }
}

#[derive(Deserialize, Clone, Default)]
pub struct AuthState {
    pub remembered: Vec<Profile>,
    pub current: Option<Profile>,
}

#[derive(Deserialize, Clone, Default)]
struct ClaudeStatus {
    installed: bool,
    signed_in: bool,
    email: Option<String>,
}

/// One program Arcmin needs: is it here, or on its way?
#[derive(Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
enum Part {
    #[default]
    Missing,
    Working,
    Done,
    Failed,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Default)]
struct SetupState {
    claude: Part,
    git: Part,
    apple_asks: bool,
}

#[derive(Clone, PartialEq)]
enum Step {
    Pick,
    Details,
    Claude { profile: Profile },
}

// ---------- The greeting ----------

const EARLY: [&str; 4] = [
    "Up with the sun, {name}? The early bird gets the bug fix.",
    "Good morning, {name}. The stars are clocking out, so you're clocking in.",
    "Morning, {name}! Coffee's brewing and the rockets are fueling.",
    "Rise and shine, {name}. First light, first launch.",
];
const MORNING: [&str; 4] = [
    "Good morning, {name}! Ready to launch something?",
    "Morning, {name}. The universe compiled overnight. Mostly.",
    "Rise and shine, {name}. Your planets missed you.",
    "Hey {name}, fresh morning, fresh orbit. Let's build.",
];
const AFTERNOON: [&str; 4] = [
    "Good afternoon, {name}. A perfect orbit for getting things done.",
    "Hey {name}, the afternoon sun is basically a giant desk lamp.",
    "Afternoon, {name}! Halfway through the day, fully in orbit.",
    "Welcome back, {name}. Post-lunch power hour starts now.",
];
const EVENING: [&str; 4] = [
    "Good evening, {name}. Golden hour, golden ideas.",
    "Evening, {name}! The stars are just coming out to watch you work.",
    "Hey {name}, nothing beats an evening build session.",
    "Evening, {name}. The sky's getting dark, the ideas are getting bright.",
];
const LATE: [&str; 4] = [
    "Hey {name}, nothing like late-night developing!",
    "Burning the midnight starlight, {name}?",
    "Night shift, {name}. The best ideas show up after dark.",
    "Hi {name}. The moon's up, so are you. Let's make something.",
];
const DEEP: [&str; 4] = [
    "Still up, {name}? You, the night owls and the Mars rovers.",
    "{name}, it's the quiet hours. The bugs are asleep. Strike now.",
    "Hello, {name}. Only astronauts and legends are awake right now.",
    "Can't sleep, {name}? Neither can the stars. Let's build.",
];

const JOKES: [&str; 12] = [
    "How do you throw a party in space? You planet.",
    "Why didn't the Sun go to college? It already had a million degrees.",
    "Why do developers love dark mode? Because light attracts bugs.",
    "What's a planet's favorite music? Neptunes.",
    "What did Saturn say to Mars? Give me a ring sometime.",
    "Why was the asteroid so good at school? It was a little rock star.",
    "How does the Moon cut its hair? Eclipse it.",
    "Why did the developer go broke? They used up all their cache.",
    "A database walks into a bar, sees two tables and asks: mind if I join you?",
    "Why did the star get detention? It wouldn't stop twinkling in class.",
    "How do astronauts keep their code clean? They space it out.",
    "What do you call a tick on the Moon? A luna-tick.",
];

fn pick<'a>(list: &[&'a str], seed: f64) -> &'a str {
    list[((seed * list.len() as f64) as usize).min(list.len() - 1)]
}

fn greeting_lines(hour: u32, seed: f64) -> &'static [&'static str; 4] {
    let _ = seed;
    match hour {
        5..=7 => &EARLY,
        8..=11 => &MORNING,
        12..=16 => &AFTERNOON,
        17..=20 => &EVENING,
        21..=23 | 0 => &LATE,
        _ => &DEEP,
    }
}

// ---------- The screen ----------

#[derive(Serialize)]
struct StartArgs {
    first: String,
    last: String,
    email: String,
    phone: String,
    remember: bool,
}

#[derive(Serialize)]
struct IdArgs {
    id: String,
}

#[derive(Serialize)]
struct OwnArgs {
    own: bool,
}

#[component]
pub fn Welcome(state: AuthState, on_done: Callback<Profile>) -> impl IntoView {
    let hour = js_sys::Date::new_0().get_hours();
    let line = pick(greeting_lines(hour, 0.0), js_sys::Math::random());
    let joke = pick(&JOKES, js_sys::Math::random());

    let remembered = RwSignal::new(state.remembered.clone());
    let step = RwSignal::new(if state.remembered.is_empty() { Step::Details } else { Step::Pick });

    let first = RwSignal::new(String::new());
    let last = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let phone = RwSignal::new(String::new());
    let remember = RwSignal::new(true);
    let working = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let claude = RwSignal::new(None::<ClaudeStatus>);
    let waiting_for_claude = RwSignal::new(false);
    let setup = RwSignal::new(SetupState::default());

    // The name in the greeting: whoever is signing in, as soon as we know it.
    let name = move || {
        let typed = first.get();
        if !typed.trim().is_empty() {
            return typed.trim().to_string();
        }
        match step.get() {
            Step::Claude { profile } => profile.first,
            _ => remembered.with(|r| if r.len() == 1 { r[0].first.clone() } else { "stargazer".into() }),
        }
    };

    // Look for Claude (and Git) on this computer.
    let look = move || {
        claude.set(None);
        leptos::task::spawn_local(async move {
            if let Ok(state) = tauri::call::<_, SetupState>("setup_look", &()).await {
                setup.set(state);
            }
            match tauri::call::<_, ClaudeStatus>("claude_status", &OwnArgs { own: false }).await {
                Ok(status) => claude.set(Some(status)),
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    tauri::listen_here::<SetupState>("setup", move |now| {
        let before = setup.get_untracked();
        setup.set(now);
        if before.claude == Part::Working && now.claude == Part::Done {
            look();
        }
    });

    // After signing in, connect Claude unless this profile already has.
    let after_sign_in = move |profile: Profile| {
        if profile.claude == "none" {
            step.set(Step::Claude { profile });
            look();
        } else {
            on_done.run(profile);
        }
    };

    leptos::task::spawn_local(async move {
        tauri::listen::<bool>("claude_login", move |ok| {
            if !waiting_for_claude.get_untracked() {
                return;
            }
            waiting_for_claude.set(false);
            if ok {
                if let Step::Claude { mut profile } = step.get_untracked() {
                    profile.claude = "own".into();
                    on_done.run(profile);
                }
            } else {
                problem.set(Some("Claude sign-in didn't finish. Try again.".into()));
            }
        })
        .await;
    });

    let continue_as = move |profile: Profile| {
        working.set(true);
        problem.set(None);
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Profile>("profile_continue", &IdArgs { id: profile.id.clone() }).await {
                Ok(p) => after_sign_in(p),
                Err(e) => problem.set(Some(e)),
            }
            working.set(false);
        });
    };

    let forget = move |id: String| {
        remembered.update(|r| r.retain(|x| x.id != id));
        if remembered.with_untracked(|r| r.is_empty()) {
            step.set(Step::Details);
        }
        leptos::task::spawn_local(async move {
            let _ = tauri::call::<_, ()>("profile_forget", &IdArgs { id }).await;
        });
    };

    let submit_details = move |ev: web_sys::SubmitEvent| {
        ev.prevent_default();
        working.set(true);
        problem.set(None);
        let args = StartArgs { first: first.get_untracked(), last: last.get_untracked(), email: email.get_untracked(), phone: phone.get_untracked(), remember: remember.get_untracked() };
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Profile>("profile_start", &args).await {
                Ok(profile) => after_sign_in(profile),
                Err(e) => problem.set(Some(e)),
            }
            working.set(false);
        });
    };

    let use_shared = move |_| {
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Profile>("claude_use_shared", &()).await {
                Ok(p) => on_done.run(p),
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let sign_in_claude = move |_| {
        problem.set(None);
        waiting_for_claude.set(true);
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("claude_sign_in", &()).await {
                waiting_for_claude.set(false);
                problem.set(Some(e));
            }
        });
    };

    let set_up = move |_| {
        problem.set(None);
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("setup_start", &()).await {
                problem.set(Some(e));
            }
        });
    };

    let open = |url: &'static str| {
        move |_| {
            leptos::task::spawn_local(async move {
                #[derive(Serialize)]
                struct LinkArgs {
                    url: &'static str,
                }
                let _ = tauri::call::<_, ()>("open_link", &LinkArgs { url }).await;
            });
        }
    };

    let body = move || match step.get() {
        Step::Pick => view! {
            <div class="step">
                <p class="step-title">"Welcome back. Who's flying today?"</p>
                <div class="people">
                    <For each=move || remembered.get() key=|p| p.id.clone() let:person>
                        {
                            let p = person.clone();
                            let id = person.id.clone();
                            view! {
                                <div class="person">
                                    <button class="person-main" disabled=move || working.get() on:click=move |_| continue_as(p.clone())>
                                        <span class="avatar">{person.initials()}</span>
                                        <span class="person-text">
                                            <span class="person-name">"Continue as " {person.first.clone()}</span>
                                            <span class="person-detail">{person.email.clone()}</span>
                                        </span>
                                    </button>
                                    <button class="person-forget" title="Forget on this computer" on:click=move |_| forget(id.clone())>
                                        "Forget"
                                    </button>
                                </div>
                            }
                        }
                    </For>
                </div>
                <button class="link-button" on:click=move |_| step.set(Step::Details)>"Someone else? Sign in"</button>
            </div>
        }
        .into_any(),

        Step::Details => view! {
            <form class="step" on:submit=submit_details>
                <p class="step-title">"Let's get you set up."</p>
                <div class="fields">
                    <label class="field">
                        <span>"First name"</span>
                        <input autocomplete="given-name" required prop:value=move || first.get() on:input:target=move |ev| first.set(ev.target().value()) />
                    </label>
                    <label class="field">
                        <span>"Last name"</span>
                        <input autocomplete="family-name" required prop:value=move || last.get() on:input:target=move |ev| last.set(ev.target().value()) />
                    </label>
                    <label class="field wide">
                        <span>"Email"</span>
                        <input type="email" autocomplete="email" required prop:value=move || email.get() on:input:target=move |ev| email.set(ev.target().value()) />
                    </label>
                    <label class="field wide">
                        <span>"Phone number"</span>
                        <input type="tel" autocomplete="tel" required placeholder="(555) 123-4567" prop:value=move || phone.get() on:input:target=move |ev| phone.set(ev.target().value()) />
                    </label>
                </div>
                <RememberToggle remember=remember />
                <button class="primary" type="submit" disabled=move || working.get()>"Continue"</button>
                <Show when=move || !remembered.with(|r| r.is_empty())>
                    <button class="link-button" type="button" on:click=move |_| step.set(Step::Pick)>"Back"</button>
                </Show>
            </form>
        }
        .into_any(),

        Step::Claude { profile } => {
            let first_name = profile.first.clone();
            view! {
                <div class="step">
                    <p class="step-title">"Last step: connect your Claude."</p>
                    <p class="step-note">
                        "Arcmin's helpers run on your own Claude plan. Each profile can have its own, so your usage stays yours, " {first_name} "."
                    </p>
                    {move || match claude.get() {
                        None => view! { <div class="checking"><span class="spinner"></span>"Looking for Claude on this computer\u{2026}"</div> }.into_any(),
                        Some(status) if !status.installed => view! {
                            <div class="claude-missing">
                                <div class="need-parts">
                                    <SetupPart name="Claude Code" what="Needs a paid Claude plan (Pro or higher)." part=Signal::derive(move || setup.get().claude) />
                                    <SetupPart name="Git" what="Keeps helpers out of each other's way. Free." part=Signal::derive(move || setup.get().git) />
                                </div>
                                {move || match setup.get().claude {
                                    Part::Working | Part::Done => view! {
                                        <p class="need-note">"This can take a few minutes. You can leave this window open and do something else."</p>
                                    }
                                    .into_any(),
                                    now => view! {
                                        {(now == Part::Failed).then(|| view! {
                                            <p class="need-note">"Claude Code didn't install. Check your internet connection, then try again."</p>
                                        })}
                                        <div class="row">
                                            <button class="primary" on:click=set_up>
                                                {if now == Part::Failed { "Try again" } else { "Set it up for me" }}
                                            </button>
                                            <button class="link-button" on:click=move |_| look()>"Check again"</button>
                                        </div>
                                        {(now == Part::Failed).then(|| view! {
                                            <button class="link-button need-own" on:click=open("https://code.claude.com/docs/en/setup")>"Install it myself"</button>
                                        })}
                                    }
                                    .into_any(),
                                }}
                                <AppleAsks setup=setup />
                            </div>
                        }
                        .into_any(),
                        Some(status) => view! {
                            <Show
                                when=move || waiting_for_claude.get()
                                fallback={
                                    let status = status.clone();
                                    move || {
                                        let status = status.clone();
                                        view! {
                                            <div class="methods">
                                                {status.signed_in.then(|| view! {
                                                    <button class="choice method" on:click=use_shared>
                                                        <span class="method-icon planet"></span>
                                                        <span class="choice-text">
                                                            <span class="choice-label">"Use the Claude on this computer"</span>
                                                            <span class="choice-detail">{status.email.clone().unwrap_or_else(|| "Already signed in".into())}</span>
                                                        </span>
                                                    </button>
                                                })}
                                                <button class="choice method" on:click=sign_in_claude>
                                                    <span class="method-icon key"></span>
                                                    <span class="choice-text">
                                                        <span class="choice-label">"Sign in to my own Claude"</span>
                                                        <span class="choice-detail">"Opens Claude's sign-in page in your browser"</span>
                                                    </span>
                                                </button>
                                            </div>
                                        }
                                    }
                                }
                            >
                                <div class="checking">
                                    <span class="spinner"></span>
                                    "Finish signing in to Claude in your browser. Arcmin will carry on by itself."
                                </div>
                            </Show>
                            <Show when=move || setup.get().git != Part::Done>
                                <div class="need-parts">
                                    <SetupPart name="Git" what="Keeps helpers out of each other's way. Optional." part=Signal::derive(move || setup.get().git) />
                                </div>
                                <Show when=move || matches!(setup.get().git, Part::Missing | Part::Failed)>
                                    <div class="row">
                                        <button class="link-button" on:click=set_up>
                                            {move || if setup.get().git == Part::Failed { "Try Git again" } else { "Add Git for me" }}
                                        </button>
                                        <button class="link-button" on:click=open("https://git-scm.com/install")>"Install it myself"</button>
                                    </div>
                                </Show>
                                <AppleAsks setup=setup />
                            </Show>
                        }
                        .into_any(),
                    }}
                </div>
            }
            .into_any()
        }
    };

    view! {
        <div class="welcome-screen">
            <div class="welcome-card glass">
                <img class="welcome-logo" src="assets/arcmin-logo.svg" alt="" />
                <h1 class="greeting">{move || line.replace("{name}", &name())}</h1>
                <p class="joke">{joke}</p>
                {body}
                <Show when=move || problem.get().is_some()>
                    <p class="problem-line">{move || problem.get().unwrap_or_default()}</p>
                </Show>
            </div>
        </div>
    }
}

/// One program on the setup list, with how it's going.
#[component]
fn SetupPart(name: &'static str, what: &'static str, part: Signal<Part>) -> impl IntoView {
    let state = move || match part.get() {
        Part::Missing => ("missing", "Not here yet"),
        Part::Working => ("working", "Installing"),
        Part::Done => ("done", "Ready"),
        Part::Failed => ("failed", "Didn't work"),
    };
    view! {
        <div class=move || format!("need-part {}", state().0)>
            <span class="need-dot"></span>
            <span class="choice-text">
                <span class="choice-label">{name}</span>
                <span class="choice-detail">{what}</span>
            </span>
            <span class="need-state" role="status">{move || state().1}</span>
        </div>
    }
}

#[component]
fn AppleAsks(setup: RwSignal<SetupState>) -> impl IntoView {
    view! {
        <Show when=move || setup.get().apple_asks>
            <p class="need-note">"Your Mac is asking to install its developer tools (that's where Git comes from). Click Install in that window."</p>
        </Show>
    }
}

#[component]
fn RememberToggle(remember: RwSignal<bool>) -> impl IntoView {
    view! {
        <button type="button" class="remember" class:on=move || remember.get() on:click=move |_| remember.update(|r| *r = !*r)>
            <span class="switch"><span class="knob"></span></span>
            <span class="choice-text">
                <span class="choice-label">"Remember me on this device"</span>
                <span class="choice-detail">"Next time, one click signs you in."</span>
            </span>
        </button>
    }
}
