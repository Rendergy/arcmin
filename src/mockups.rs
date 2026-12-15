//! Design Mockups: the card in a helper's conversation, and the page where the user picks 1 of 2
//! pictures, then sees 2 fine-tuned versions beside their favorite, twice. The card goes away once
//! they've settled, skipped, or said they don't like any.

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use crate::tauri;

#[derive(Clone, Deserialize, PartialEq)]
pub struct Shot {
    pub label: String,
    pub prompt: String,
    pub state: String,
    #[serde(default)]
    pub path: String,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Round {
    pub shots: Vec<Shot>,
    pub pick: Option<usize>,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
pub struct Favorite {
    pub round: usize,
    pub shot: usize,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct MockupSet {
    pub id: String,
    pub helper: String,
    pub helper_name: String,
    pub subject: String,
    pub shape: String,
    pub created: u64,
    pub rounds: Vec<Round>,
    pub state: String,
    #[serde(default)]
    pub favorite: Option<Favorite>,
    #[serde(default)]
    pub final_path: Option<String>,
    #[serde(default)]
    pub problem: Option<String>,
}

impl MockupSet {
    pub fn open(&self) -> bool {
        !matches!(self.state.as_str(), "done" | "skipped" | "rejected")
    }

    fn current(&self) -> Option<&Round> {
        self.rounds.last()
    }

    fn painted(&self) -> (usize, usize) {
        self.current().map(|r| (r.shots.iter().filter(|s| s.state == "done").count(), r.shots.len())).unwrap_or((0, 0))
    }

    /// The user's favorite so far.
    fn favorite(&self) -> Option<Favorite> {
        self.favorite.or_else(|| {
            self.rounds.iter().enumerate().rev().find_map(|(round, r)| r.pick.map(|shot| Favorite { round, shot }))
        })
    }

    fn favorite_shot(&self) -> Option<&Shot> {
        self.favorite().and_then(|f| self.rounds.get(f.round)?.shots.get(f.shot))
    }

    /// A line saying where the set is up to.
    pub fn status(&self) -> String {
        let (done, total) = self.painted();
        match self.state.as_str() {
            "needs_setup" => "Image Studio needs its one-time download first".into(),
            "painting" if self.rounds.len() == 1 => format!("Making {total} ideas · {done} of {total} ready"),
            "painting" => format!("Fine-tuning your pick · {done} of {total} ready"),
            "picking" => format!("Round {} of 3 is ready for you to pick", self.rounds.len()),
            "thinking" => "Planning 2 fine-tuned versions…".into(),
            "done" => "Final pick locked in".into(),
            "rejected" => "None of these".into(),
            _ => "Skipped".into(),
        }
    }
}

#[derive(Deserialize)]
pub struct MockupChanged {
    pub project: String,
    pub set: MockupSet,
}

#[derive(Serialize)]
struct SetArgs<'a> {
    project: &'a str,
    set: &'a str,
}

#[derive(Serialize)]
struct PickArgs<'a> {
    project: &'a str,
    set: &'a str,
    /// The picture picked, or none to keep the favorite.
    index: Option<usize>,
}

fn shape_ratio(shape: &str) -> &'static str {
    match shape {
        "wide" => "16 / 9",
        "tall" => "9 / 16",
        _ => "1 / 1",
    }
}

/// The card in a helper's conversation: where the mockups are up to, and the Design Mockups button.
#[component]
pub fn MockupCard(set: Signal<MockupSet>, project: String, on_open: Callback<String>, on_setup: Callback<()>) -> impl IntoView {
    let problem = RwSignal::new(None::<String>);
    let s = move || set.get();
    let project2 = project.clone();
    let resume = move || {
        let (project, id) = (project.clone(), set.get_untracked().id);
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("mockup_resume", &SetArgs { project: &project, set: &id }).await {
                problem.set(Some(e));
            }
        });
    };
    let skip = move || {
        let (project, id) = (project2.clone(), set.get_untracked().id);
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("mockup_skip", &SetArgs { project: &project, set: &id }).await {
                problem.set(Some(e));
            }
        });
    };
    view! {
        <div class="mockup-card" class:ready=move || s().state == "picking" class:done=move || !s().open()>
            <div class="mockup-card-head">
                <span class="mockup-icon"></span>
                <div class="mockup-card-text">
                    <p class="mockup-card-title">"Design Mockups · " {move || s().subject}</p>
                    <p class="mockup-card-status">{move || s().status()}</p>
                </div>
            </div>
            <div class="mockup-strip">
                {move || {
                    let set = s();
                    let mut shots: Vec<Shot> = set.favorite_shot().cloned().into_iter().collect();
                    shots.extend(set.current().map(|r| r.shots.clone()).unwrap_or_default());
                    shots.dedup_by(|a, b| !a.path.is_empty() && a.path == b.path);
                    let ratio = shape_ratio(&set.shape);
                    shots
                        .into_iter()
                        .take(10)
                        .map(|shot| {
                            let painted = shot.state == "done";
                            view! {
                                <span class="mockup-thumb" class:painting=matches!(shot.state.as_str(), "painting" | "checking") style:aspect-ratio=ratio>
                                    {painted.then(|| view! { <img src=tauri::file_url(&shot.path) alt="" /> })}
                                </span>
                            }
                        })
                        .collect_view()
                }}
            </div>
            {move || problem.get().or_else(|| s().problem).map(|p| view! { <p class="mockup-problem">{p}</p> })}
            <div class="mockup-card-actions">
                {move || {
                    let set = s();
                    match set.state.as_str() {
                        "needs_setup" => view! {
                            <button class="primary small" on:click=move |_| on_setup.run(())>"Set up Image Studio"</button>
                            <button class="ghost-button small" on:click={let resume = resume.clone(); move |_| resume()}>"Paint them now"</button>
                        }
                        .into_any(),
                        "done" | "skipped" | "rejected" => ().into_any(),
                        _ => {
                            let id = set.id.clone();
                            view! {
                                <button class="primary small design-button" on:click=move |_| on_open.run(id.clone())>
                                    "Design Mockups"
                                </button>
                            }
                            .into_any()
                        }
                    }
                }}
                <Show when=move || s().open()>
                    <button class="link-button" on:click={let skip = skip.clone(); move |_| skip()}>"Skip mockups"</button>
                </Show>
            </div>
        </div>
    }
}

/// One picture on the page: one of this round's, or the favorite from before (no number).
#[derive(Clone)]
struct Choice {
    shot: Shot,
    /// Its place in this round; none for the favorite.
    index: Option<usize>,
}

/// The Design Mockups page: pick 1 of 2, then keep the favorite or switch, twice.
#[component]
pub fn MockupPage(set: Signal<Option<MockupSet>>, project: String, on_close: Callback<()>) -> impl IntoView {
    // The picture picked, with the round it was picked in, so a new round starts fresh. From round
    // two the favorite starts out picked: going on without touching anything keeps it.
    let picked = RwSignal::new(None::<(usize, Option<usize>)>);
    let problem = RwSignal::new(None::<String>);
    // A click is on its way to Arcmin, so a second one doesn't count for the next round.
    let sending = RwSignal::new(false);
    let rounds = Memo::new(move |_| set.with(|s| s.as_ref().map(|s| s.rounds.len()).unwrap_or(0)));
    let has_favorite = Memo::new(move |_| set.with(|s| s.as_ref().is_some_and(|s| s.favorite().is_some())));
    let chosen = move || -> Option<Option<usize>> {
        picked.get().filter(|(r, _)| *r == rounds.get()).map(|(_, i)| i).or_else(|| has_favorite.get().then_some(None))
    };

    let project = StoredValue::new(project);
    // Runs one of the page's actions. `close` goes back to the chat when it worked.
    let act = move |command: &'static str, index: Option<usize>, close: bool| {
        let Some(id) = set.with_untracked(|s| s.as_ref().map(|s| s.id.clone())) else { return };
        if sending.get_untracked() {
            return;
        }
        sending.set(true);
        problem.set(None);
        leptos::task::spawn_local(async move {
            let project = project.get_value();
            let result = if command == "mockup_pick" {
                tauri::call::<_, ()>(command, &PickArgs { project: &project, set: &id, index }).await
            } else {
                tauri::call::<_, ()>(command, &SetArgs { project: &project, set: &id }).await
            };
            sending.set(false);
            match result {
                Ok(()) if close => on_close.run(()),
                Ok(()) => {}
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let steps = ["Direction", "Fine-tune", "Final"];

    view! {
        <div class="mockup-page">
            {move || set.get().map(|s| {
                let round = s.rounds.len();
                let ratio = shape_ratio(&s.shape);
                let state = s.state.clone();
                let done = state == "done";
                let picking = state == "picking";
                let favorite = s.favorite_shot().cloned();
                let final_path = favorite.as_ref().map(|f| f.path.clone()).unwrap_or_default();
                let final_label = favorite.as_ref().map(|f| f.label.clone()).unwrap_or_default();
                let mut options: Vec<Choice> = Vec::new();
                if state == "thinking" {
                    // Between rounds: the favorite, and two places where its new versions will be.
                    options.extend(favorite.clone().map(|shot| Choice { shot, index: None }));
                    let blank = |label: &str| Shot { label: label.into(), prompt: String::new(), state: "painting".into(), path: String::new() };
                    options.extend([blank("New version"), blank("Another version")].into_iter().enumerate().map(|(i, shot)| Choice { shot, index: Some(i) }));
                } else {
                    options.extend(favorite.clone().map(|shot| Choice { shot, index: None }));
                    let shots = s.current().map(|r| r.shots.clone()).unwrap_or_default();
                    options.extend(shots.into_iter().enumerate().map(|(i, shot)| Choice { shot, index: Some(i) }));
                }
                let count = options.len();
                let compare = picking && favorite.is_some();
                let big = options.clone();
                let shape = s.shape.clone();
                let any_new = s.current().is_some_and(|r| r.shots.iter().any(|x| x.state == "done"));
                view! {
                    <header class="mockup-head">
                        <div>
                            <p class="mockup-kicker">{format!("Design Mockups · {}", s.helper_name)}</p>
                            <h1>{s.subject.clone()}</h1>
                        </div>
                        <div class="mockup-steps">
                            {steps
                                .iter()
                                .enumerate()
                                .map(|(i, name)| {
                                    let now = if state == "thinking" { round + 1 } else { round };
                                    let class = if done || i + 1 < now { "mockup-step past" } else if i + 1 == now { "mockup-step now" } else { "mockup-step" };
                                    view! {
                                        <span class=class>
                                            <b>{i + 1}</b>
                                            {*name}
                                        </span>
                                    }
                                })
                                .collect_view()}
                        </div>
                        <button class="card-close mockup-close" on:click=move |_| on_close.run(()) aria-label="Close">"×"</button>
                    </header>
                    {if done {
                        view! {
                            <div class="mockup-final">
                                <img src=tauri::file_url(&final_path) alt="" style:aspect-ratio=ratio />
                                <div class="mockup-final-text">
                                    <h2>"Locked in"</h2>
                                    <p>{format!("{} will use \u{201c}{}\u{201d} as the reference for {}. It's saved in the project's mockups folder.", s.helper_name, final_label, s.subject)}</p>
                                    <button class="primary" on:click=move |_| on_close.run(())>"Back to the project"</button>
                                </div>
                            </div>
                        }
                        .into_any()
                    } else {
                        let lead = match state.as_str() {
                            "picking" if round == 1 => "Which one is closer to what you want?",
                            "picking" if !any_new => "The new versions didn't come out. Your favorite is safe.",
                            "picking" if round == 2 => "Your favorite, and 2 fine-tuned versions of it. Still your favorite, or is a new one better?",
                            "picking" => "Last round. Keep your favorite, or switch to one of these.",
                            "needs_setup" => "Image Studio needs its one-time download before these can be painted.",
                            _ if favorite.is_some() => "Making 2 fine-tuned versions of your favorite. This takes a minute or two.",
                            _ => "Making 2 ideas. This takes a minute or two, and you can close this page while you wait.",
                        };
                        view! {
                            <p class="mockup-lead">{lead}</p>
                            // Small changes are hard to see side by side, so the one picked also shows large.
                            {compare.then(|| view! {
                                <div class="mockup-big">
                                    {move || {
                                        let now = chosen();
                                        big.iter()
                                            .find(|o| Some(o.index) == now)
                                            .map(|o| view! { <img src=tauri::file_url(&o.shot.path) alt=o.shot.prompt.clone() style:aspect-ratio=ratio /> })
                                    }}
                                </div>
                            })}
                            <div class=format!("mockup-grid n{count} {shape}") class:compare=compare style=format!("--n:{count}")>
                                {options
                                    .into_iter()
                                    .enumerate()
                                    .map(|(place, Choice { shot, index })| {
                                        let ready = shot.state == "done";
                                        let failed = shot.state == "failed";
                                        let painting = matches!(shot.state.as_str(), "painting" | "checking");
                                        view! {
                                            <button
                                                class="mockup-option"
                                                class:chosen=move || picking && chosen() == Some(index)
                                                class:painting=painting
                                                disabled=!ready || !picking
                                                aria-pressed=move || (picking && chosen() == Some(index)).to_string()
                                                style:animation-delay=format!("{}ms", place * 50)
                                                on:click=move |_| picked.set(Some((rounds.get_untracked(), index)))
                                            >
                                                <span class="mockup-frame" style:aspect-ratio=ratio>
                                                    {if ready {
                                                        view! { <img src=tauri::file_url(&shot.path) alt=shot.prompt.clone() /> }.into_any()
                                                    } else if failed {
                                                        view! { <span class="mockup-failed">"This one didn't come out"</span> }.into_any()
                                                    } else {
                                                        view! { <span class="mockup-wait"></span> }.into_any()
                                                    }}
                                                </span>
                                                <span class="mockup-label">
                                                    {match index {
                                                        None => view! { <span class="mockup-number favorite">"Your favorite"</span> }.into_any(),
                                                        Some(i) => view! { <span class="mockup-number">{i + 1}</span> }.into_any(),
                                                    }}
                                                    {shot.label.clone()}
                                                </span>
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        }
                        .into_any()
                    }}
                    {move || problem.get().map(|p| view! { <p class="studio-problem">{p}</p> })}
                    <Show when=move || !done>
                        <footer class="mockup-foot">
                            <Show when=move || picking>
                                <button
                                    class="primary"
                                    disabled=move || chosen().is_none() || sending.get()
                                    on:click=move |_| {
                                        if let Some(index) = chosen() {
                                            act("mockup_pick", index, false);
                                        }
                                    }
                                >
                                    {move || match chosen() {
                                        None => "Pick one".to_string(),
                                        Some(None) if round >= 3 => "Lock in my favorite".to_string(),
                                        Some(None) => "Keep my favorite, show 2 more".to_string(),
                                        Some(Some(i)) if round >= 3 => format!("Lock in #{}", i + 1),
                                        Some(Some(i)) => format!("Pick #{} and fine-tune it", i + 1),
                                    }}
                                </button>
                            </Show>
                            <Show when=move || has_favorite.get() && round < 3 || has_favorite.get() && !picking>
                                <button class="ghost-button" disabled=move || sending.get() on:click=move |_| act("mockup_use_favorite", None, false)>
                                    "My favorite is perfect, use it now"
                                </button>
                            </Show>
                            <Show when=move || picking>
                                <button class="ghost-button" disabled=move || sending.get() on:click=move |_| act("mockup_reject", None, true)>
                                    "I don't like any of these"
                                </button>
                            </Show>
                            <button class="link-button" disabled=move || sending.get() on:click=move |_| act("mockup_skip", None, true)>
                                "Skip mockups"
                            </button>
                        </footer>
                    </Show>
                }
            })}
        </div>
    }
}
