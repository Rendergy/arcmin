//! Image Studio: describe a picture, and it's painted on your own graphics card.

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use crate::tauri;

#[derive(Clone, Deserialize, Default)]
struct PartStatus {
    label: String,
    size: f64,
    have: f64,
}

#[derive(Clone, Deserialize, Default)]
pub struct Status {
    pub ready: bool,
    downloading: bool,
    making: bool,
    pub total: f64,
    pub have: f64,
    parts: Vec<PartStatus>,
    preview: String,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Picture {
    id: String,
    prompt: String,
    width: u32,
    height: u32,
    seed: i64,
    seconds: f32,
    path: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Incoming {
    Download { label: String, have: f64, total: f64 },
    Checking { label: String },
    Ready,
    DownloadStopped { text: Option<String> },
    Phase { phase: String },
    Step { step: u32, steps: u32, preview: bool },
    Done { picture: Picture },
    Failed { text: String },
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Square,
    Wide,
    Tall,
}

impl Shape {
    fn size(self) -> (u32, u32) {
        match self {
            Shape::Square => (768, 768),
            Shape::Wide => (1024, 576),
            Shape::Tall => (576, 1024),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Shape::Square => "Square",
            Shape::Wide => "Wide",
            Shape::Tall => "Tall",
        }
    }
}

/// A picture being made right now.
#[derive(Clone, PartialEq)]
struct Making {
    prompt: String,
    phase: String,
    step: u32,
    steps: u32,
    /// Bumped whenever a new preview is ready, so the picture reloads.
    preview: u32,
    shape: Shape,
}

#[derive(Serialize)]
struct MakeArgs<'a> {
    prompt: &'a str,
    width: u32,
    height: u32,
    seed: Option<i64>,
}

#[derive(Serialize)]
struct IdArgs<'a> {
    id: &'a str,
}

#[derive(Serialize)]
struct ShowArgs<'a> {
    id: Option<&'a str>,
}

#[derive(Serialize)]
struct IdeaArgs<'a> {
    idea: &'a str,
}

const IDEAS: [&str; 12] = [
    "A cozy cabin under the northern lights",
    "A friendly robot watering a garden on the moon",
    "A neon city street in the rain at night",
    "A dragon made of stars curling around a planet",
    "A tiny fox astronaut floating in space",
    "A floating island with waterfalls at sunrise",
    "A lighthouse on a cliff in a purple storm",
    "A treehouse village glowing with lanterns",
    "A cat wizard reading a giant spellbook",
    "An underwater temple with glowing jellyfish",
    "A retro rocket launching over a desert",
    "A cup of cocoa on a snowy windowsill",
];

fn gb(bytes: f64) -> String {
    format!("{:.1} GB", bytes / 1e9)
}

fn now_ms() -> f64 {
    js_sys::Date::now()
}

#[component]
pub fn ImageStudio() -> impl IntoView {
    let status = RwSignal::new(None::<Status>);
    let pictures = RwSignal::new(Vec::<Picture>::new());
    let prompt = RwSignal::new(String::new());
    let shape = RwSignal::new(Shape::Square);
    let making = RwSignal::new(None::<Making>);
    let problem = RwSignal::new(None::<String>);
    let viewing = RwSignal::new(None::<Picture>);
    let polishing = RwSignal::new(false);
    let checking = RwSignal::new(None::<String>);
    let current_part = RwSignal::new(String::new());
    // For the download speed: (time in ms, bytes) a few seconds back.
    let speed_mark = StoredValue::new((0.0f64, 0.0f64));
    let speed = RwSignal::new(0.0f64);
    let ideas_shift = RwSignal::new((js_sys::Math::random() * 12.0) as usize);

    let load = move || {
        leptos::task::spawn_local(async move {
            if let Ok(s) = tauri::call::<_, Status>("images_status", &()).await {
                if s.making && making.get_untracked().is_none() {
                    making.set(Some(Making { prompt: String::new(), phase: "paint".into(), step: 0, steps: 4, preview: 0, shape: Shape::Square }));
                }
                status.set(Some(s));
            }
            if let Ok(list) = tauri::call::<_, Vec<Picture>>("images_list", &()).await {
                pictures.set(list);
            }
        });
    };
    load();

    tauri::listen_here("images", move |event: Incoming| match event {
        Incoming::Download { label, have, total } => {
            checking.set(None);
            current_part.set(label);
            let (t0, b0) = speed_mark.get_value();
            let t = now_ms();
            if t0 == 0.0 || have < b0 {
                speed_mark.set_value((t, have));
            } else if t - t0 > 2500.0 {
                let s = (have - b0) / ((t - t0) / 1000.0);
                speed.update(|old| *old = if *old == 0.0 { s } else { *old * 0.6 + s * 0.4 });
                speed_mark.set_value((t, have));
            }
            status.update(|s| {
                if let Some(s) = s {
                    s.downloading = true;
                    s.have = have;
                    s.total = total;
                }
            });
        }
        Incoming::Checking { label } => checking.set(Some(label)),
        Incoming::Ready => {
            checking.set(None);
            load();
        }
        Incoming::DownloadStopped { text } => {
            checking.set(None);
            speed.set(0.0);
            speed_mark.set_value((0.0, 0.0));
            problem.set(text);
            load();
        }
        Incoming::Phase { phase } => making.update(|m| {
            if let Some(m) = m {
                m.phase = phase;
            }
        }),
        Incoming::Step { step, steps, preview } => making.update(|m| {
            if let Some(m) = m {
                m.step = step;
                m.steps = steps;
                if preview {
                    m.preview = step;
                }
            }
        }),
        Incoming::Done { picture } => {
            making.set(None);
            pictures.update(|l| l.insert(0, picture));
        }
        Incoming::Failed { text } => {
            making.set(None);
            if !text.is_empty() {
                problem.set(Some(text));
            }
        }
    });

    let download = move || {
        problem.set(None);
        speed_mark.set_value((0.0, 0.0));
        status.update(|s| {
            if let Some(s) = s {
                s.downloading = true;
            }
        });
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("images_download", &()).await {
                problem.set(Some(e));
            }
        });
    };
    let pause = move || {
        leptos::task::spawn_local(async move {
            let _ = tauri::call::<_, ()>("images_pause", &()).await;
        });
    };

    let make = move |text: String, seed: Option<i64>, as_shape: Shape| {
        if text.trim().is_empty() || making.get_untracked().is_some() {
            return;
        }
        problem.set(None);
        let (width, height) = as_shape.size();
        making.set(Some(Making { prompt: text.clone(), phase: "load".into(), step: 0, steps: 4, preview: 0, shape: as_shape }));
        leptos::task::spawn_local(async move {
            if let Err(e) = tauri::call::<_, ()>("image_make", &MakeArgs { prompt: &text, width, height, seed }).await {
                making.set(None);
                problem.set(Some(e));
            }
        });
    };
    let make_now = move || make(prompt.get_untracked(), None, shape.get_untracked());

    let stop = move || {
        leptos::task::spawn_local(async move {
            let _ = tauri::call::<_, ()>("image_stop", &()).await;
        });
    };

    let polish = move || {
        let idea = prompt.get_untracked();
        if idea.trim().is_empty() || polishing.get_untracked() {
            return;
        }
        polishing.set(true);
        problem.set(None);
        leptos::task::spawn_local(async move {
            match tauri::call::<_, String>("image_polish", &IdeaArgs { idea: &idea }).await {
                Ok(text) => prompt.set(text),
                Err(e) => problem.set(Some(e)),
            }
            polishing.set(false);
        });
    };

    let ready = move || status.with(|s| s.as_ref().map(|s| s.ready).unwrap_or(false));

    view! {
        <section class="studio">
            <Show when=move || status.with(|s| s.as_ref().map(|s| !s.ready).unwrap_or(false))>
                <Setup
                    status=Signal::derive(move || status.get().unwrap_or_default())
                    checking=checking
                    current=current_part
                    speed=speed
                    problem=problem
                    on_download=Callback::new(move |_: ()| download())
                    on_pause=Callback::new(move |_: ()| pause())
                />
            </Show>
            <Show when=ready>
                <div class="studio-compose glass">
                    <textarea
                        class="studio-prompt"
                        rows="3"
                        placeholder="Describe a picture… a place, a creature, a mood, a style"
                        prop:value=move || prompt.get()
                        on:input=move |ev| prompt.set(event_target_value(&ev))
                        on:keydown=move |ev: web_sys::KeyboardEvent| {
                            if ev.key() == "Enter" && !ev.shift_key() {
                                ev.prevent_default();
                                make_now();
                            }
                        }
                    ></textarea>
                    <Show when=move || prompt.with(|p| p.trim().is_empty())>
                        <div class="studio-ideas">
                            <span class="studio-ideas-label">"Try one:"</span>
                            {move || {
                                let shift = ideas_shift.get();
                                (0..4)
                                    .map(|i| {
                                        let idea = IDEAS[(shift + i * 3) % IDEAS.len()];
                                        view! { <button class="idea-chip" on:click=move |_| prompt.set(idea.to_string())>{idea}</button> }
                                    })
                                    .collect_view()
                            }}
                            <button class="link-button" on:click=move |_| ideas_shift.update(|s| *s += 1)>"More ideas"</button>
                        </div>
                    </Show>
                    <div class="studio-row">
                        <div class="shape-pick">
                            {[Shape::Square, Shape::Wide, Shape::Tall]
                                .into_iter()
                                .map(|s| {
                                    view! {
                                        <button class="shape-option" class:active=move || shape.get() == s on:click=move |_| shape.set(s)>
                                            <span class=format!("shape-icon {}", s.label().to_lowercase())></span>
                                            {s.label()}
                                        </button>
                                    }
                                })
                                .collect_view()}
                        </div>
                        <div class="top-spacer"></div>
                        <button
                            class="ghost-button"
                            disabled=move || polishing.get() || prompt.with(|p| p.trim().is_empty())
                            on:click=move |_| polish()
                            title="Claude adds detail about light, color and style"
                        >
                            {move || if polishing.get() { "Polishing…" } else { "Polish my words" }}
                        </button>
                        <button
                            class="primary make-button"
                            disabled=move || making.with(|m| m.is_some()) || prompt.with(|p| p.trim().is_empty())
                            on:click=move |_| make_now()
                        >
                            {move || if making.with(|m| m.is_some()) { "Painting…" } else { "Make it" }}
                        </button>
                    </div>
                </div>
                {move || problem.get().map(|p| view! { <p class="studio-problem">{p}</p> })}
                <div class="gallery">
                    <Show when=move || making.with(|m| m.is_some())>
                        <Forming
                            making=Signal::derive(move || making.get())
                            preview=status.with_untracked(|s| s.as_ref().map(|s| s.preview.clone()).unwrap_or_default())
                            on_stop=Callback::new(move |_: ()| stop())
                        />
                    </Show>
                    <For each=move || pictures.get() key=|p| p.id.clone() let:picture>
                        {
                            let p = picture.clone();
                            let ratio = format!("{} / {}", picture.width, picture.height);
                            view! {
                                <button class="gallery-item" style:aspect-ratio=ratio on:click=move |_| viewing.set(Some(p.clone()))>
                                    <img src=tauri::file_url(&picture.path) alt=picture.prompt.clone() loading="lazy" />
                                    <span class="gallery-caption">{picture.prompt.clone()}</span>
                                </button>
                            }
                        }
                    </For>
                </div>
                <Show when=move || pictures.with(|l| l.is_empty()) && making.with(|m| m.is_none())>
                    <p class="gallery-empty">"Your pictures will gather here."</p>
                </Show>
            </Show>
            {move || viewing.get().map(|p| view! {
                <leptos::portal::Portal>
                <Lightbox
                    picture=p.clone()
                    on_close=Callback::new(move |_: ()| viewing.set(None))
                    on_again=Callback::new(move |p: Picture| {
                        viewing.set(None);
                        let s = if p.width > p.height { Shape::Wide } else if p.height > p.width { Shape::Tall } else { Shape::Square };
                        make(p.prompt, None, s);
                    })
                    on_use=Callback::new(move |text: String| {
                        viewing.set(None);
                        prompt.set(text);
                    })
                    on_deleted=Callback::new(move |id: String| {
                        viewing.set(None);
                        pictures.update(|l| l.retain(|p| p.id != id));
                    })
                />
                </leptos::portal::Portal>
            })}
        </section>
    }
}

/// The first visit: a one-time download, with its progress.
#[component]
fn Setup(
    status: Signal<Status>,
    checking: RwSignal<Option<String>>,
    current: RwSignal<String>,
    speed: RwSignal<f64>,
    problem: RwSignal<Option<String>>,
    on_download: Callback<()>,
    on_pause: Callback<()>,
) -> impl IntoView {
    let downloading = move || status.with(|s| s.downloading);
    let started = move || status.with(|s| s.have > 0.0);
    let pct = move || status.with(|s| if s.total > 0.0 { s.have / s.total * 100.0 } else { 0.0 });
    let eta = move || {
        let sp = speed.get();
        if sp < 1.0 {
            return String::new();
        }
        let secs = status.with(|s| s.total - s.have) / sp;
        let when = if secs < 90.0 { "about a minute left".to_string() } else { format!("about {} min left", (secs / 60.0).round() as u64) };
        format!(" · {:.0} MB/s · {when}", sp / 1e6)
    };
    view! {
        <div class="studio-setup glass">
            <div class="setup-orb" class:spinning=downloading>
                <span class="setup-core"></span>
                <span class="setup-ring"></span>
                <span class="setup-ring two"></span>
            </div>
            <h1>"Image Studio"</h1>
            <p class="setup-lead">"Turn words into pictures, right on your computer. Free and private: your pictures never leave your PC."</p>
            <div class="setup-facts">
                <span>"One-time download · " {move || gb(status.with(|s| s.total))}</span>
                <span>"Paints on your graphics card"</span>
                <span>"No account, no limits"</span>
            </div>
            <Show when=move || downloading() || started()>
                <div class="setup-progress">
                    <div class="setup-bar"><span style:width=move || format!("{:.1}%", pct())></span></div>
                    <p class="setup-progress-text">
                        {move || {
                            let (have, total) = status.with(|s| (s.have, s.total));
                            match checking.get() {
                                Some(label) => format!("Checking the {}…", label.to_lowercase()),
                                None if downloading() => {
                                    let part = current.get();
                                    let part = if part.is_empty() { String::new() } else { format!("{part} · ") };
                                    format!("{part}{} of {}{}", gb(have), gb(total), eta())
                                }
                                None => format!("Paused at {} of {}", gb(have), gb(total)),
                            }
                        }}
                    </p>
                    <div class="setup-parts">
                        {move || {
                            status
                                .with(|s| s.parts.clone())
                                .into_iter()
                                .map(|p| {
                                    let done = p.have >= p.size;
                                    view! {
                                        <span class="setup-part" class:done=done>
                                            <span class="part-dot"></span>
                                            {p.label.clone()}
                                            <span class="part-size">{if p.size >= 1e9 { gb(p.size) } else { format!("{:.0} MB", p.size / 1e6) }}</span>
                                        </span>
                                    }
                                })
                                .collect_view()
                        }}
                    </div>
                </div>
            </Show>
            {move || problem.get().map(|p| view! { <p class="studio-problem">{p}</p> })}
            <div class="setup-actions">
                {move || if downloading() {
                    view! { <button class="ghost-button" on:click=move |_| on_pause.run(())>"Pause"</button> }.into_any()
                } else {
                    let label = if started() { "Resume download".to_string() } else { format!("Download ({})", gb(status.with_untracked(|s| s.total))) };
                    view! { <button class="primary" on:click=move |_| on_download.run(())>{label}</button> }.into_any()
                }}
            </div>
            <p class="setup-note">"FLUX.1 schnell by Black Forest Labs (Apache 2.0), run by stable-diffusion.cpp."</p>
        </div>
    }
}

/// The picture being painted: the live preview sharpening, with the steps around it.
#[component]
fn Forming(making: Signal<Option<Making>>, preview: String, on_stop: Callback<()>) -> impl IntoView {
    let m = move || making.get();
    let ratio = move || m().map(|m| m.shape.size()).map(|(w, h)| format!("{w} / {h}")).unwrap_or_default();
    let text = move || {
        let Some(m) = m() else { return String::new() };
        match m.phase.as_str() {
            "load" => "Waking up the painter…".to_string(),
            "finish" => "Adding the finishing touches…".to_string(),
            _ if m.step == 0 => "Gathering stardust…".to_string(),
            _ => format!("Painting · step {} of {}", m.step, m.steps),
        }
    };
    let progress = move || {
        let Some(m) = m() else { return 0.0 };
        match m.phase.as_str() {
            "load" => 0.08,
            "finish" => 0.94,
            _ => 0.14 + 0.74 * m.step as f64 / m.steps.max(1) as f64,
        }
    };
    let blur = move || match m().map(|m| m.step).unwrap_or(0) {
        0 | 1 => 14,
        2 => 8,
        3 => 4,
        _ => 1,
    };
    let src = move || m().filter(|m| m.preview > 0).map(|m| format!("{}?v={}", tauri::file_url(&preview), m.preview));
    view! {
        <div class="gallery-item forming" style:aspect-ratio=ratio>
            <div class="forming-nebula"></div>
            {move || src().map(|src| view! { <img class="forming-preview" src=src style:filter=format!("blur({}px) saturate(1.2)", blur()) alt="" /> })}
            <div class="forming-stars">
                {(0..14).map(|i| view! { <span style=format!("--i:{i}")></span> }).collect_view()}
            </div>
            <div class="forming-info">
                <div class="forming-bar"><span style:width=move || format!("{:.0}%", progress() * 100.0)></span></div>
                <p>{text}</p>
                <button class="link-button" on:click=move |_| on_stop.run(())>"Stop"</button>
            </div>
        </div>
    }
}

#[component]
fn Lightbox(picture: Picture, on_close: Callback<()>, on_again: Callback<Picture>, on_use: Callback<String>, on_deleted: Callback<String>) -> impl IntoView {
    let confirm = RwSignal::new(false);
    let saved = RwSignal::new(false);
    let id = picture.id.clone();
    let (id2, id3, id4) = (id.clone(), id.clone(), id.clone());
    let (p_again, p_use) = (picture.clone(), picture.prompt.clone());
    view! {
        <div class="lightbox" on:click=move |_| on_close.run(())>
            <div class="lightbox-body" on:click=|ev| ev.stop_propagation()>
                <img class="lightbox-image" src=tauri::file_url(&picture.path) alt=picture.prompt.clone() />
                <div class="lightbox-side glass">
                    <button class="card-close" on:click=move |_| on_close.run(())>"×"</button>
                    <p class="lightbox-prompt">{picture.prompt.clone()}</p>
                    <p class="lightbox-meta">{format!("{} × {} · painted in {:.0}s · seed {}", picture.width, picture.height, picture.seconds, picture.seed)}</p>
                    <div class="lightbox-actions">
                        <button class="primary" on:click=move |_| on_again.run(p_again.clone())>"Make another like this"</button>
                        <button class="ghost-button" on:click=move |_| on_use.run(p_use.clone())>"Use these words"</button>
                        <button
                            class="ghost-button"
                            on:click=move |_| {
                                let id = id2.clone();
                                leptos::task::spawn_local(async move {
                                    if let Ok(true) = tauri::call::<_, bool>("image_save_copy", &IdArgs { id: &id }).await {
                                        saved.set(true);
                                    }
                                });
                            }
                        >
                            {move || if saved.get() { "Saved" } else { "Save a copy…" }}
                        </button>
                        <button
                            class="ghost-button"
                            on:click=move |_| {
                                let id = id3.clone();
                                leptos::task::spawn_local(async move {
                                    let _ = tauri::call::<_, ()>("image_show", &ShowArgs { id: Some(&id) }).await;
                                });
                            }
                        >
                            "Show in folder"
                        </button>
                        {move || {
                            let id = id4.clone();
                            if confirm.get() {
                                view! {
                                    <div class="lightbox-confirm">
                                        <span>"Delete this picture?"</span>
                                        <button
                                            class="danger-button"
                                            on:click=move |_| {
                                                let id = id.clone();
                                                leptos::task::spawn_local(async move {
                                                    if tauri::call::<_, ()>("image_delete", &IdArgs { id: &id }).await.is_ok() {
                                                        on_deleted.run(id);
                                                    }
                                                });
                                            }
                                        >
                                            "Delete"
                                        </button>
                                        <button class="link-button" on:click=move |_| confirm.set(false)>"Keep it"</button>
                                    </div>
                                }
                                .into_any()
                            } else {
                                view! { <button class="link-button delete-link" on:click=move |_| confirm.set(true)>"Delete"</button> }.into_any()
                            }
                        }}
                    </div>
                </div>
            </div>
        </div>
    }
}

/// For Settings: the pictures folder.
pub fn show_folder() {
    leptos::task::spawn_local(async move {
        let _ = tauri::call::<_, ()>("image_show", &ShowArgs { id: None }).await;
    });
}
