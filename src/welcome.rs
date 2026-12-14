//! Signing in: a greeting that fits the time of day (and a joke), one-click sign-in for
//! remembered profiles, a one-time code the first time, and connecting the profile's Claude.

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
    pub codes_ready: bool,
    pub dev: bool,
}

#[derive(Deserialize, Clone, Default)]
struct ClaudeStatus {
    installed: bool,
    signed_in: bool,
    email: Option<String>,
}

#[derive(Clone, PartialEq)]
enum Step {
    Pick,
    Details,
    /// Choose how to get the code, then type it in.
    Code { profile: Profile, sent: bool },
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
}

#[derive(Serialize)]
struct IdArgs {
    id: String,
}

#[derive(Serialize)]
struct SendArgs {
    id: String,
    via: String,
}

#[derive(Serialize)]
struct VerifyArgs {
    id: String,
    code: String,
    remember: bool,
}

#[derive(Serialize)]
struct SkipArgs {
    id: String,
    remember: bool,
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
    let codes_ready = state.codes_ready;
    let dev = state.dev;

    let first = RwSignal::new(String::new());
    let last = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let phone = RwSignal::new(String::new());
    let code = RwSignal::new(String::new());
    let remember = RwSignal::new(true);
    let working = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let claude = RwSignal::new(None::<ClaudeStatus>);
    let waiting_for_claude = RwSignal::new(false);

    // The name in the greeting: whoever is signing in, as soon as we know it.
    let name = move || {
        let typed = first.get();
        if !typed.trim().is_empty() {
            return typed.trim().to_string();
        }
        match step.get() {
            Step::Code { profile, .. } | Step::Claude { profile } => profile.first,
            _ => remembered.with(|r| if r.len() == 1 { r[0].first.clone() } else { "stargazer".into() }),
        }
    };

    // After the code, connect Claude unless this profile already has.
    let after_sign_in = move |profile: Profile| {
        if profile.claude == "none" {
            step.set(Step::Claude { profile });
            claude.set(None);
            leptos::task::spawn_local(async move {
                if let Ok(status) = tauri::call::<_, ClaudeStatus>("claude_status", &OwnArgs { own: false }).await {
                    claude.set(Some(status));
                }
            });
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
                Err(e) => {
                    // The saved sign-in ended: go straight to a new code.
                    remembered.update(|r| r.retain(|x| x.id != profile.id));
                    first.set(profile.first.clone());
                    last.set(profile.last.clone());
                    email.set(profile.email.clone());
                    phone.set(profile.phone.clone());
                    problem.set(Some(e));
                    step.set(Step::Code { profile, sent: false });
                }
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
        let args = StartArgs { first: first.get_untracked(), last: last.get_untracked(), email: email.get_untracked(), phone: phone.get_untracked() };
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Profile>("profile_start", &args).await {
                Ok(profile) => step.set(Step::Code { profile, sent: false }),
                Err(e) => problem.set(Some(e)),
            }
            working.set(false);
        });
    };

    let send_code = move |profile: Profile| {
        working.set(true);
        problem.set(None);
        code.set(String::new());
        leptos::task::spawn_local(async move {
            match tauri::call::<_, ()>("code_send", &SendArgs { id: profile.id.clone(), via: "email".into() }).await {
                Ok(()) => step.set(Step::Code { profile, sent: true }),
                Err(e) => problem.set(Some(e)),
            }
            working.set(false);
        });
    };

    let verify = move |profile: Profile| {
        working.set(true);
        problem.set(None);
        let args = VerifyArgs { id: profile.id, code: code.get_untracked(), remember: remember.get_untracked() };
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Profile>("code_verify", &args).await {
                Ok(p) => after_sign_in(p),
                Err(e) => problem.set(Some(e)),
            }
            working.set(false);
        });
    };

    let skip = move |profile: Profile| {
        working.set(true);
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Profile>("code_skip", &SkipArgs { id: profile.id, remember: remember.get_untracked() }).await {
                Ok(p) => after_sign_in(p),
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

    let check_claude_again = move |_| {
        claude.set(None);
        leptos::task::spawn_local(async move {
            if let Ok(status) = tauri::call::<_, ClaudeStatus>("claude_status", &OwnArgs { own: false }).await {
                claude.set(Some(status));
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
                <button class="primary" type="submit" disabled=move || working.get()>"Continue"</button>
                <Show when=move || !remembered.with(|r| r.is_empty())>
                    <button class="link-button" type="button" on:click=move |_| step.set(Step::Pick)>"Back"</button>
                </Show>
            </form>
        }
        .into_any(),

        Step::Code { profile, sent: false } => {
            let p_email = profile.clone();
            let p_skip = profile.clone();
            view! {
                <div class="step">
                    <p class="step-title">"First, a quick check that it's you."</p>
                    <p class="step-note">"Where should we send your one-time code?"</p>
                    <div class="methods">
                        <button class="choice method" disabled=move || working.get() on:click=move |_| send_code(p_email.clone())>
                            <span class="method-icon email"></span>
                            <span class="choice-text">
                                <span class="choice-label">"Email me a code"</span>
                                <span class="choice-detail">{profile.email.clone()}</span>
                            </span>
                        </button>
                        <button class="choice method" disabled=true>
                            <span class="method-icon phone"></span>
                            <span class="choice-text">
                                <span class="choice-label">"Text me a code"</span>
                                <span class="choice-detail">{profile.phone.clone()} " \u{b7} coming soon"</span>
                            </span>
                        </button>
                    </div>
                    <Show when=move || !codes_ready && dev>
                        <div class="dev-note">
                            "Codes aren't set up in this build yet."
                            <button class="link-button" on:click={
                                let p = p_skip.clone();
                                move |_| skip(p.clone())
                            }>"Skip for now (developer build)"</button>
                        </div>
                    </Show>
                </div>
            }
            .into_any()
        }

        Step::Code { profile, sent: true } => {
            let p_verify = profile.clone();
            let p_again = profile.clone();
            view! {
                <form class="step" on:submit=move |ev: web_sys::SubmitEvent| {
                    ev.prevent_default();
                    verify(p_verify.clone());
                }>
                    <p class="step-title">"Check your email."</p>
                    <p class="step-note">"We sent a code to " <b>{profile.email.clone()}</b> "."</p>
                    <input
                        class="code-input"
                        inputmode="numeric"
                        autocomplete="one-time-code"
                        maxlength="10"
                        placeholder="\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}"
                        prop:value=move || code.get()
                        on:input:target=move |ev| code.set(ev.target().value().chars().filter(|c| c.is_ascii_digit()).collect())
                    />
                    <RememberToggle remember=remember />
                    <button class="primary" type="submit" disabled=move || working.get() || code.with(|c| c.len() < 6)>"Sign in"</button>
                    <button class="link-button" type="button" disabled=move || working.get() on:click=move |_| send_code(p_again.clone())>
                        "Send a new code"
                    </button>
                </form>
            }
            .into_any()
        }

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
                                <p>"Arcmin needs Claude Code installed on this computer. It's free to install and uses your Claude plan."</p>
                                <div class="row">
                                    <button class="primary" on:click=open("https://claude.com/claude-code")>"Get Claude Code"</button>
                                    <button class="link-button" on:click=check_claude_again>"I installed it, check again"</button>
                                </div>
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
