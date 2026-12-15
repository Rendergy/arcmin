//! Design Mockups: the card in a helper's conversation, and the page where the user narrows 10
//! pictures down to 4, then 2, then their final pick.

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
    pub final_path: Option<String>,
    #[serde(default)]
    pub problem: Option<String>,
}

impl MockupSet {
    pub fn open(&self) -> bool {
        !matches!(self.state.as_str(), "done" | "skipped")
    }

    fn current(&self) -> Option<&Round> {
        self.rounds.last()
    }

    fn painted(&self) -> (usize, usize) {
        self.current().map(|r| (r.shots.iter().filter(|s| s.state == "done").count(), r.shots.len())).unwrap_or((0, 0))
    }

    /// The final picture, as the user picked it in round three.
    fn final_shot(&self) -> Option<&Shot> {
        let r = self.rounds.get(2)?;
        r.pick.and_then(|p| r.shots.get(p))
    }

    /// A line saying where the set is up to.
    pub fn status(&self) -> String {
        let (done, total) = self.painted();
        match self.state.as_str() {
            "needs_setup" => "Image Studio needs its one-time download first".into(),
            "painting" if self.rounds.len() == 1 => format!("Painting {} ideas · {done} of {total} ready", total),
            "painting" => format!("Painting round {} · {done} of {total} ready", self.rounds.len()),
            "picking" => format!("Round {} of 3 is ready for you to pick", self.rounds.len()),
            "thinking" => "Writing deeper takes on your pick…".into(),
            "done" => "Final pick locked in".into(),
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
    index: usize,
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
                    let shots: Vec<Shot> = match set.final_shot() {
                        Some(f) => vec![f.clone()],
                        None => set.current().map(|r| r.shots.clone()).unwrap_or_default(),
                    };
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
                        "skipped" => ().into_any(),
                        _ => {
                            let id = set.id.clone();
                            view! {
                                <button class="primary small design-button" on:click=move |_| on_open.run(id.clone())>
                                    {if set.state == "done" { "Look again" } else { "Design Mockups" }}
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

/// The Design Mockups page: pick one per round, 10 → 4 → 2.
#[component]
pub fn MockupPage(set: Signal<Option<MockupSet>>, project: String, on_close: Callback<()>) -> impl IntoView {
    // The picture picked, with the round it was picked in, so a new round starts unpicked.
    let picked = RwSignal::new(None::<(usize, usize)>);
    let problem = RwSignal::new(None::<String>);
    let rounds = Memo::new(move |_| set.with(|s| s.as_ref().map(|s| s.rounds.len()).unwrap_or(0)));
    let chosen = move || picked.get().filter(|(r, _)| *r == rounds.get()).map(|(_, i)| i);

    let pick = move || {
        let (Some(index), Some(s)) = (picked.get_untracked().filter(|(r, _)| *r == rounds.get_untracked()).map(|(_, i)| i), set.get_untracked()) else { return };
        let project = project.clone();
        problem.set(None);
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("mockup_pick", &PickArgs { project: &project, set: &s.id, index }).await {
                problem.set(Some(e));
            }
        });
    };

    let steps = ["Direction", "Details", "Final"];

    view! {
        <div class="mockup-page">
            {move || set.get().map(|s| {
                let pick = pick.clone();
                let round = s.rounds.len();
                let ratio = shape_ratio(&s.shape);
                let shots = s.current().map(|r| r.shots.clone()).unwrap_or_default();
                let state = s.state.clone();
                let path_picks: Vec<String> = s
                    .rounds
                    .iter()
                    .filter_map(|r| r.pick.and_then(|p| r.shots.get(p)).map(|x| x.path.clone()))
                    .collect();
                let done = state == "done";
                let final_path = s.final_shot().map(|f| f.path.clone()).unwrap_or_default();
                let final_label = s.final_shot().map(|f| f.label.clone()).unwrap_or_default();
                let picking = state == "picking";
                let count = shots.len();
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
                                    let class = if done || i + 1 < round { "mockup-step past" } else if i + 1 == round { "mockup-step now" } else { "mockup-step" };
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
                    {(!path_picks.is_empty() && !done).then(|| view! {
                        <div class="mockup-path">
                            <span>"Your picks so far"</span>
                            {path_picks.iter().map(|p| view! { <img src=tauri::file_url(p) alt="" style:aspect-ratio=ratio /> }).collect_view()}
                        </div>
                    })}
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
                            "picking" if round == 1 => "Pick the direction you like best.",
                            "picking" if round == 2 => "Here's your pick in more depth. Which take is closest?",
                            "picking" => "Last step: choose the final look.",
                            "thinking" => "Writing deeper takes on your pick…",
                            "needs_setup" => "Image Studio needs its one-time download before these can be painted.",
                            _ => "Painting… you can pick once they're all ready.",
                        };
                        view! {
                            <p class="mockup-lead">{lead}</p>
                            <div class=format!("mockup-grid n{count}")>
                                {shots
                                    .into_iter()
                                    .enumerate()
                                    .map(|(i, shot)| {
                                        let ready = shot.state == "done";
                                        let failed = shot.state == "failed";
                                        let painting = matches!(shot.state.as_str(), "painting" | "checking");
                                        view! {
                                            <button
                                                class="mockup-option"
                                                class:chosen=move || chosen() == Some(i)
                                                class:painting=painting
                                                disabled=!ready || !picking
                                                style:animation-delay=format!("{}ms", i * 50)
                                                on:click=move |_| picked.set(Some((rounds.get_untracked(), i)))
                                            >
                                                <span class="mockup-frame" style:aspect-ratio=ratio>
                                                    {if ready {
                                                        view! { <img src=tauri::file_url(&shot.path) alt=shot.prompt.clone() /> }.into_any()
                                                    } else if failed {
                                                        view! { <span class="mockup-failed">"Couldn't paint this one"</span> }.into_any()
                                                    } else {
                                                        view! { <span class="mockup-wait"></span> }.into_any()
                                                    }}
                                                    <span class="mockup-number">{i + 1}</span>
                                                </span>
                                                <span class="mockup-label">{shot.label.clone()}</span>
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
                            <button class="primary" disabled=move || chosen().is_none() || !picking on:click={let pick = pick.clone(); move |_| pick()}>
                                {move || match chosen() {
                                    None => "Pick one".to_string(),
                                    Some(i) if round >= 3 => format!("Lock in #{}", i + 1),
                                    Some(i) => format!("Continue with #{}", i + 1),
                                }}
                            </button>
                        </footer>
                    </Show>
                }
            })}
        </div>
    }
}
