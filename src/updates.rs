//! Telling people about a new Arcmin: a prompt after signing in, and a yellow button in the top bar
//! for as long as the update is waiting.

use std::time::Duration;

use leptos::prelude::*;
use serde::Deserialize;

use crate::{markdown, tauri};

/// How often to look again while Arcmin stays open.
const AGAIN: Duration = Duration::from_secs(4 * 60 * 60);

#[derive(Deserialize, Clone, PartialEq)]
struct UpdateInfo {
    version: String,
    current: String,
    notes: String,
}

#[derive(Deserialize, Clone, Copy)]
struct Progress {
    have: f64,
    total: Option<f64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Prompt {
    Closed,
    Offer,
    /// They chose to skip: say what that means first.
    Skipping,
    Installing,
}

#[derive(Clone, Copy)]
pub struct Updates {
    found: RwSignal<Option<UpdateInfo>>,
    prompt: RwSignal<Prompt>,
    progress: RwSignal<Option<Progress>>,
    problem: RwSignal<Option<String>>,
    working: RwSignal<usize>,
}

impl Updates {
    /// Look for an update now (opening the prompt if there is one), and again every few hours
    /// (only showing the yellow button, so nobody is interrupted).
    pub fn watch() -> Self {
        let me = Self {
            found: RwSignal::new(None),
            prompt: RwSignal::new(Prompt::Closed),
            progress: RwSignal::new(None),
            problem: RwSignal::new(None),
            working: RwSignal::new(0),
        };
        me.look(true);
        if let Ok(timer) = set_interval_with_handle(move || me.look(false), AGAIN) {
            on_cleanup(move || timer.clear());
        }
        tauri::listen_here::<Progress>("update", move |p| me.progress.set(Some(p)));
        me
    }

    fn look(self, open: bool) {
        // Not while one is installing: the check would replace the update being installed.
        if self.prompt.get_untracked() != Prompt::Closed {
            return;
        }
        leptos::task::spawn_local(async move {
            // No internet, or no release yet: nothing to tell.
            let Ok(Some(info)) = tauri::call::<_, Option<UpdateInfo>>("update_check", &()).await else { return };
            let _ = self.found.try_set(Some(info));
            if open {
                self.open();
            }
        });
    }

    fn open(self) {
        self.problem.try_set(None);
        self.prompt.try_set(Prompt::Offer);
        leptos::task::spawn_local(async move {
            if let Ok(n) = tauri::call::<_, usize>("update_helpers_working", &()).await {
                self.working.try_set(n);
            }
        });
    }

    fn install(self) {
        self.problem.set(None);
        self.progress.set(None);
        self.prompt.set(Prompt::Installing);
        leptos::task::spawn_local(async move {
            // When it works, Arcmin closes and the new one opens, so only problems come back.
            if let Err(e) = tauri::call::<_, ()>("update_install", &()).await {
                self.problem.try_set(Some(e));
                self.prompt.try_set(Prompt::Offer);
            }
        });
    }
}

/// The yellow button at the top right while an update is waiting.
#[component]
pub fn UpdateButton(updates: Updates) -> impl IntoView {
    view! {
        <Show when=move || updates.found.with(|f| f.is_some())>
            <button class="update-button" title="See what's new" on:click=move |_| updates.open()>
                <span class="update-dot"></span>
                "Update available"
            </button>
        </Show>
    }
}

#[component]
pub fn UpdatePrompt(updates: Updates) -> impl IntoView {
    let Updates { found, prompt, progress, problem, working } = updates;
    let percent = move || progress.get().and_then(|p| p.total.filter(|t| *t > 0.0).map(|t| (p.have / t * 100.0).clamp(0.0, 100.0)));
    let version = move || found.with(|f| f.as_ref().map(|u| u.version.clone()).unwrap_or_default());

    let offer = move || {
        let info = found.get()?;
        let notes = if info.notes.trim().is_empty() { "- Fixes and improvements".to_string() } else { info.notes };
        Some(view! {
            <p class="update-kicker">"New version"</p>
            <h1 id="update-title">"Arcmin " {info.version}</h1>
            <p class="update-have">"You have " {info.current}</p>
            <h2>"What's new"</h2>
            <div class="update-notes" inner_html=markdown::to_html(&notes)></div>
            <Show when=move || working.get() != 0>
                <p class="update-careful">
                    "Helpers are working right now. Updating closes Arcmin and stops them partway, so you may want to let them finish first."
                </p>
            </Show>
            <Show when=move || problem.get().is_some()>
                <p class="problem-line">{move || problem.get().unwrap_or_default()}</p>
            </Show>
            <div class="update-actions">
                <button class="primary" on:click=move |_| updates.install()>"Update Arcmin"</button>
                <button class="link-button" on:click=move |_| prompt.set(Prompt::Skipping)>"Skip for now"</button>
            </div>
        })
    };

    view! {
        <Show when=move || prompt.get() != Prompt::Closed>
            <div class="update-page">
                <div class="update-card glass" role="dialog" aria-modal="true" aria-labelledby="update-title">
                    {move || match prompt.get() {
                        Prompt::Closed => ().into_any(),
                        Prompt::Offer => offer().into_any(),
                        Prompt::Skipping => view! {
                            <p class="update-kicker">"Before you skip"</p>
                            <h1 id="update-title">"Older versions can have bugs"</h1>
                            <p class="update-text">
                                "The version you have could run into problems that Arcmin " {version} " may already fix. We recommend updating soon."
                            </p>
                            <p class="update-text">"When you're ready, click the yellow button at the top right."</p>
                            <div class="update-actions">
                                <button class="primary" on:click=move |_| updates.install()>"Update Arcmin"</button>
                                <button class="link-button" on:click=move |_| prompt.set(Prompt::Closed)>"Skip anyway"</button>
                            </div>
                        }
                        .into_any(),
                        Prompt::Installing => view! {
                            <p class="update-kicker">"Updating"</p>
                            <h1 id="update-title">"Getting Arcmin " {version}</h1>
                            <div class="update-track">
                                <div class="update-fill" style=move || format!("width:{:.0}%", percent().unwrap_or(0.0))></div>
                            </div>
                            <p class="update-text" role="status">
                                {move || match percent() {
                                    Some(p) if p >= 100.0 => "Installing. Arcmin will close and open again by itself.".to_string(),
                                    Some(p) => format!("{p:.0}% downloaded"),
                                    None => "Starting the download\u{2026}".into(),
                                }}
                            </p>
                        }
                        .into_any(),
                    }}
                </div>
            </div>
        </Show>
    }
}
