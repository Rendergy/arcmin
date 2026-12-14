//! The Projects board: Planning, Building and Finished columns of square cards, each showing a
//! picture of the project. Drag a card to move it; finishing a project sets off a supernova.

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use crate::tauri;

#[derive(Deserialize, Clone, PartialEq)]
pub(crate) struct Project {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub stage: String,
    pub hue: u16,
    pub shot: Option<String>,
    pub shot_at: Option<u64>,
    #[serde(default)]
    pub folder: Option<String>,
    /// "ask", "edits" or "auto".
    #[serde(default)]
    pub trust: String,
}

#[derive(Deserialize, Clone, PartialEq)]
struct OpenWindow {
    id: u32,
    app: String,
    title: String,
    preview: String,
}

const STAGES: [(&str, &str); 3] = [("planning", "Planning"), ("building", "Building"), ("finished", "Finished")];
const KINDS: [(&str, &str, &str); 4] = [
    ("game", "Game", "Something to play"),
    ("website", "Website", "Pages people visit"),
    ("app", "App or software", "A tool people use"),
    ("mix", "Mix", "A bit of everything"),
];

pub(crate) fn kind_label(kind: &str) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).map(|k| k.1).unwrap_or("Project")
}

#[derive(Serialize)]
struct CreateArgs {
    name: String,
    kind: String,
}

#[derive(Serialize)]
struct MoveArgs {
    id: String,
    stage: String,
    before: Option<String>,
}

#[derive(Serialize)]
struct IdArgs {
    id: String,
}

#[derive(Serialize)]
struct RenameArgs {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct CaptureArgs {
    id: String,
    window: u32,
}

#[component]
pub fn Board() -> impl IntoView {
    let projects = RwSignal::new(Vec::<Project>::new());
    let loaded = RwSignal::new(false);
    let dragging = RwSignal::new(None::<String>);
    let drop_column = RwSignal::new(None::<&'static str>);
    let nova = RwSignal::new(None::<String>);
    let creating = RwSignal::new(false);
    let picturing = RwSignal::new(None::<Project>);
    let problem = RwSignal::new(None::<String>);
    // The project that's open, if any.
    let opened = RwSignal::new(None::<String>);

    leptos::task::spawn_local(async move {
        match tauri::call::<_, Vec<Project>>("projects_list", &()).await {
            Ok(list) => projects.set(list),
            Err(e) => problem.set(Some(e)),
        }
        loaded.set(true);
        // Then refresh pictures from any project windows that are open.
        if let Ok(list) = tauri::call::<_, Vec<Project>>("projects_refresh_shots", &()).await {
            projects.set(list);
        }
    });

    let move_card = move |id: String, stage: &'static str, before: Option<String>| {
        let was = projects.with_untracked(|l| l.iter().find(|p| p.id == id).map(|p| p.stage.clone()));
        if was.as_deref() == Some("finished") && stage == "finished" && before.is_none() {
            // Dropped where it already was.
        }
        // Move it on screen right away; the saved order follows.
        projects.update(|list| {
            if let Some(at) = list.iter().position(|p| p.id == id) {
                let mut p = list.remove(at);
                p.stage = stage.to_string();
                let index = before
                    .as_ref()
                    .and_then(|b| list.iter().position(|x| &x.id == b))
                    .unwrap_or_else(|| list.iter().rposition(|x| x.stage == stage).map(|i| i + 1).unwrap_or(list.len()));
                list.insert(index, p);
            }
        });
        if stage == "finished" && was.as_deref() != Some("finished") {
            nova.set(Some(id.clone()));
            set_timeout(move || nova.set(None), std::time::Duration::from_millis(1800));
        }
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Vec<Project>>("project_move", &MoveArgs { id, stage: stage.into(), before }).await {
                Ok(list) => projects.set(list),
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let column = move |stage: &'static str, title: &'static str| {
        let cards = move || projects.with(|l| l.iter().filter(|p| p.stage == stage).cloned().collect::<Vec<_>>());
        let count = move || projects.with(|l| l.iter().filter(|p| p.stage == stage).count());
        view! {
            <section
                class=format!("column glass {stage}")
                class:drop=move || drop_column.get() == Some(stage)
                on:dragover=move |ev: web_sys::DragEvent| {
                    ev.prevent_default();
                    drop_column.set(Some(stage));
                }
                on:dragleave=move |_| {
                    if drop_column.get_untracked() == Some(stage) {
                        drop_column.set(None);
                    }
                }
                on:drop=move |ev: web_sys::DragEvent| {
                    ev.prevent_default();
                    drop_column.set(None);
                    if let Some(id) = dragging.get_untracked() {
                        // Dropped on a card: go before it. Dropped on empty space: go to the end.
                        let before = ev
                            .target()
                            .and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
                            .and_then(|el| el.closest(".card").ok().flatten())
                            .and_then(|card| card.get_attribute("data-id"))
                            .filter(|b| *b != id);
                        move_card(id, stage, before);
                    }
                    dragging.set(None);
                }
            >
                <header class="column-head">
                    <span class="column-dot"></span>
                    <h2>{title}</h2>
                    <span class="column-count">{count}</span>
                </header>
                <div class="cards">
                    <For each=cards key=|p| (p.id.clone(), p.shot_at, p.name.clone(), p.stage.clone()) let:project>
                        <Card
                            project=project
                            dragging=dragging
                            nova=nova
                            projects=projects
                            picturing=picturing
                            problem=problem
                            opened=opened
                        />
                    </For>
                    <Show when=move || loaded.get() && count() == 0>
                        <div class="empty-column">
                            {match stage {
                                "planning" => "New projects start here.",
                                "building" => "Drag a project here when its helpers start building.",
                                _ => "Finished projects land here.",
                            }}
                        </div>
                    </Show>
                </div>
            </section>
        }
    };

    let open_project = move || {
        let id = opened.get()?;
        let project = projects.with_untracked(|l| l.iter().find(|p| p.id == id).cloned())?;
        Some(view! {
            <crate::project::ProjectView
                project=project
                on_back=Callback::new(move |_: ()| opened.set(None))
                on_change=Callback::new(move |p: Project| {
                    projects.update(|l| {
                        if let Some(x) = l.iter_mut().find(|x| x.id == p.id) {
                            *x = p;
                        }
                    });
                })
            />
        })
    };

    view! {
        <Show when=move || opened.get().is_none() fallback=open_project>
        <section class="board">
            <header class="board-head">
                <div>
                    <h1>"Projects"</h1>
                    <p>"Drag a card to move it along. Each card shows your project's latest picture."</p>
                </div>
                <button class="primary" on:click=move |_| creating.set(true)>"New project"</button>
            </header>
            <Show when=move || problem.get().is_some()>
                <p class="problem-line" on:click=move |_| problem.set(None)>{move || problem.get().unwrap_or_default()}</p>
            </Show>
            <div class="columns">
                {STAGES.iter().map(|&(stage, title)| column(stage, title)).collect_view()}
            </div>
            <Show when=move || creating.get()>
                <NewProject
                    on_close=Callback::new(move |_: ()| creating.set(false))
                    on_created=Callback::new(move |p: Project| {
                        creating.set(false);
                        let id = p.id.clone();
                        projects.update(|l| l.insert(0, p));
                        opened.set(Some(id));
                    })
                />
            </Show>
            {move || picturing.get().map(|project| view! {
                <WindowPicker
                    project=project
                    on_close=Callback::new(move |_: ()| picturing.set(None))
                    on_done=Callback::new(move |list: Vec<Project>| {
                        picturing.set(None);
                        projects.set(list);
                    })
                />
            })}
        </section>
        </Show>
    }
}

#[component]
fn Card(
    project: Project,
    dragging: RwSignal<Option<String>>,
    nova: RwSignal<Option<String>>,
    projects: RwSignal<Vec<Project>>,
    picturing: RwSignal<Option<Project>>,
    problem: RwSignal<Option<String>>,
    opened: RwSignal<Option<String>>,
) -> impl IntoView {
    let id = StoredValue::new(project.id.clone());
    let confirm_remove = RwSignal::new(false);
    let renaming = RwSignal::new(false);
    let new_name = RwSignal::new(project.name.clone());
    let picture = project
        .shot
        .as_ref()
        .map(|path| format!("{}?v={}", tauri::file_url(path), project.shot_at.unwrap_or(0)))
        .filter(|url| !url.starts_with('?'));
    let star_style = format!("--hue:{}", project.hue);
    let for_picture = project.clone();

    let remove = move |_| {
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Vec<Project>>("project_remove", &IdArgs { id: id.get_value() }).await {
                Ok(list) => projects.set(list),
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    let save_name = move || {
        renaming.set(false);
        let name = new_name.get_untracked();
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Vec<Project>>("project_rename", &RenameArgs { id: id.get_value(), name }).await {
                Ok(list) => projects.set(list),
                Err(e) => problem.set(Some(e)),
            }
        });
    };

    view! {
        <article
            class="card"
            class:lifted=move || dragging.get().as_deref() == Some(id.get_value().as_str())
            class:nova=move || nova.get().as_deref() == Some(id.get_value().as_str())
            attr:data-id=project.id.clone()
            draggable="true"
            on:dragstart=move |ev: web_sys::DragEvent| {
                if let Some(dt) = ev.data_transfer() {
                    let _ = dt.set_data("text/plain", &id.get_value());
                    dt.set_effect_allowed("move");
                }
                dragging.set(Some(id.get_value()));
            }
            on:dragend=move |_| dragging.set(None)
            on:click=move |ev: web_sys::MouseEvent| {
                // Clicks on the card's own buttons and boxes don't open it.
                let inside_control = ev
                    .target()
                    .and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
                    .and_then(|el| el.closest(".card-tools, .card-confirm, input, button").ok().flatten())
                    .is_some();
                if !inside_control && !renaming.get_untracked() && !confirm_remove.get_untracked() {
                    opened.set(Some(id.get_value()));
                }
            }
        >
            {match picture {
                Some(src) => view! { <img class="card-picture" src=src alt="" draggable="false" /> }.into_any(),
                None => view! {
                    <div class="card-star" style=star_style>
                        <span class="star-core"></span>
                        <span class="star-ring"></span>
                    </div>
                }
                .into_any(),
            }}
            <div class="card-shade"></div>
            <div class="card-tools">
                <button class="tool" title="Update picture" on:click=move |_| picturing.set(Some(for_picture.clone()))>
                    <span class="glyph camera"></span>
                </button>
                <button class="tool" title="Rename" on:click=move |_| renaming.set(true)>
                    <span class="glyph pencil"></span>
                </button>
                <button class="tool" title="Remove from board" on:click=move |_| confirm_remove.set(true)>
                    <span class="glyph cross"></span>
                </button>
            </div>
            <div class="card-text">
                <Show
                    when=move || renaming.get()
                    fallback=move || view! { <h3>{move || new_name.get()}</h3> }
                >
                    <input
                        class="rename"
                        prop:value=move || new_name.get()
                        on:input:target=move |ev| new_name.set(ev.target().value())
                        on:keydown=move |ev: web_sys::KeyboardEvent| {
                            if ev.key() == "Enter" {
                                save_name();
                            } else if ev.key() == "Escape" {
                                renaming.set(false);
                            }
                        }
                        on:blur=move |_| save_name()
                        autofocus
                    />
                </Show>
                <p>{kind_label(&project.kind)}</p>
            </div>
            <Show when=move || confirm_remove.get()>
                <div class="card-confirm">
                    <p>"Take this project off the board? Its files stay where they are."</p>
                    <div class="row">
                        <button class="danger" on:click=remove>"Remove"</button>
                        <button class="ghost-button" on:click=move |_| confirm_remove.set(false)>"Keep"</button>
                    </div>
                </div>
            </Show>
        </article>
    }
}

#[component]
fn NewProject(on_close: Callback<()>, on_created: Callback<Project>) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let kind = RwSignal::new(None::<&'static str>);
    let name_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = name_ref.get() {
            let _ = input.focus();
        }
    });
    let working = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);

    let create = move |ev: web_sys::SubmitEvent| {
        ev.prevent_default();
        let Some(k) = kind.get_untracked() else {
            problem.set(Some("Pick what kind of project it is.".into()));
            return;
        };
        working.set(true);
        let args = CreateArgs { name: name.get_untracked(), kind: k.into() };
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Project>("project_create", &args).await {
                Ok(p) => on_created.run(p),
                Err(e) => problem.set(Some(e)),
            }
            working.set(false);
        });
    };

    view! {
        <div class="overlay" on:click=move |_| on_close.run(())>
            <form class="dialog glass" on:click=|ev| ev.stop_propagation() on:submit=create>
                <h2>"A new project"</h2>
                <label class="field wide">
                    <span>"What's it called?"</span>
                    <input
                        node_ref=name_ref
                        placeholder="My space game"
                        prop:value=move || name.get()
                        on:input:target=move |ev| name.set(ev.target().value())
                        autofocus
                    />
                </label>
                <p class="dialog-label">"What are you making?"</p>
                <div class="kinds">
                    {KINDS
                        .iter()
                        .map(|&(k, label, detail)| {
                            view! {
                                <button type="button" class="choice kind" class:on=move || kind.get() == Some(k) on:click=move |_| kind.set(Some(k))>
                                    <span class=format!("kind-icon {k}")></span>
                                    <span class="choice-text">
                                        <span class="choice-label">{label}</span>
                                        <span class="choice-detail">{detail}</span>
                                    </span>
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
                <Show when=move || problem.get().is_some()>
                    <p class="problem-line">{move || problem.get().unwrap_or_default()}</p>
                </Show>
                <div class="row end">
                    <button type="button" class="ghost-button" on:click=move |_| on_close.run(())>"Cancel"</button>
                    <button type="submit" class="primary" disabled=move || working.get() || name.with(|n| n.trim().is_empty()) || kind.get().is_none()>
                        "Create project"
                    </button>
                </div>
            </form>
        </div>
    }
}

#[component]
fn WindowPicker(project: Project, on_close: Callback<()>, on_done: Callback<Vec<Project>>) -> impl IntoView {
    let windows = RwSignal::new(None::<Vec<OpenWindow>>);
    let working = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let project_id = StoredValue::new(project.id.clone());

    let look = move || {
        windows.set(None);
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Vec<OpenWindow>>("windows_open", &()).await {
                Ok(list) => windows.set(Some(list)),
                Err(e) => {
                    windows.set(Some(Vec::new()));
                    problem.set(Some(e));
                }
            }
        });
    };
    look();

    let pick = move |window: u32| {
        working.set(true);
        leptos::task::spawn_local(async move {
            match tauri::call::<_, Vec<Project>>("project_capture", &CaptureArgs { id: project_id.get_value(), window }).await {
                Ok(list) => on_done.run(list),
                Err(e) => problem.set(Some(e)),
            }
            working.set(false);
        });
    };

    view! {
        <div class="overlay" on:click=move |_| on_close.run(())>
            <div class="dialog wide glass" on:click=|ev| ev.stop_propagation()>
                <h2>{format!("A picture for {}", project.name)}</h2>
                <p class="dialog-label">
                    "Click the window that shows your project. Arcmin remembers it and keeps the picture fresh."
                </p>
                {move || match windows.get() {
                    None => view! { <div class="checking"><span class="spinner"></span>"Looking at your open windows\u{2026}"</div> }.into_any(),
                    Some(list) if list.is_empty() => view! {
                        <p class="dialog-label">"No open windows found. Open your project's window, then look again."</p>
                    }
                    .into_any(),
                    Some(list) => view! {
                        <div class="window-grid">
                            {list
                                .into_iter()
                                .map(|w| {
                                    let id = w.id;
                                    view! {
                                        <button class="window-choice" disabled=move || working.get() on:click=move |_| pick(id)>
                                            <img src=w.preview alt="" />
                                            <span class="window-title">{w.title}</span>
                                            <span class="window-app">{w.app}</span>
                                        </button>
                                    }
                                })
                                .collect_view()}
                        </div>
                    }
                    .into_any(),
                }}
                <Show when=move || problem.get().is_some()>
                    <p class="problem-line">{move || problem.get().unwrap_or_default()}</p>
                </Show>
                <div class="row end">
                    <button class="ghost-button" on:click=move |_| look()>"Look again"</button>
                    <button class="ghost-button" on:click=move |_| on_close.run(())>"Cancel"</button>
                </div>
            </div>
        </div>
    }
}
