//! The Jobs menu in a helper's chat: one click hands the helper a common job (Claude Code's slash
//! commands, without typing them).

use leptos::prelude::*;
use serde::Serialize;

use crate::tauri;

/// (key, name, what it does)
const JOBS: [(&str, &str, &str); 6] = [
    ("review", "Review my code", "Find bugs and fix the clear ones"),
    ("security", "Check for security problems", "Look for leaks and weak spots"),
    ("tidy", "Tidy up the code", "Simpler code that works the same"),
    ("notes", "Write project notes", "A guide so every helper knows how it works"),
    ("condense", "Condense this chat", "Shrinks the history so the chat stays quick"),
    ("fresh", "Start a fresh chat", "They forget this chat. Their work stays"),
];

#[derive(Serialize)]
struct JobArgs {
    project: String,
    helper: String,
    job: String,
}

#[component]
pub fn JobsButton(project: StoredValue<String>, helper: Signal<Option<String>>, busy: Signal<bool>, problem: RwSignal<Option<String>>) -> impl IntoView {
    let open = RwSignal::new(false);
    let run = move |job: &'static str| {
        open.set(false);
        let Some(helper) = helper.get_untracked() else { return };
        let args = JobArgs { project: project.get_value(), helper, job: job.to_string() };
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("helper_job", &args).await {
                problem.set(Some(e));
            }
        });
    };
    view! {
        <div class="jobs" on:keydown=move |ev: web_sys::KeyboardEvent| if ev.key() == "Escape" { open.set(false) }>
            <button
                class="attach jobs-button"
                class:active=move || open.get()
                aria-label="Jobs"
                aria-haspopup="menu"
                aria-expanded=move || open.get().to_string()
                title=move || if busy.get() { "Jobs (ready when they finish what they're doing)" } else { "Jobs" }
                disabled=move || helper.get().is_none() || busy.get()
                on:click=move |_| open.update(|o| *o = !*o)
            >
                <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
                    <path d="M4 20L14 10" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" />
                    <path d="M17 3l1.1 2.4L20.5 6.5 18.1 7.6 17 10l-1.1-2.4L13.5 6.5l2.4-1.1z" fill="currentColor" />
                    <circle cx="20" cy="13" r="1.3" fill="currentColor" />
                    <circle cx="11" cy="4" r="1.1" fill="currentColor" />
                </svg>
            </button>
            <Show when=move || open.get()>
                <div class="jobs-backdrop" on:click=move |_| open.set(false)></div>
                <div class="jobs-menu glass" role="menu">
                    {JOBS
                        .iter()
                        .map(|&(key, name, what)| {
                            view! {
                                <button class="jobs-item" class:fresh=key == "fresh" role="menuitem" on:click=move |_| run(key)>
                                    <span class="jobs-name">{name}</span>
                                    <span class="jobs-what">{what}</span>
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            </Show>
        </div>
    }
}
