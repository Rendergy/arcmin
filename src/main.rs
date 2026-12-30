mod attach;
mod jobs;
mod board;
mod follow;
mod images;
mod kepler;
mod markdown;
mod mockups;
mod pace;
mod project;
mod settings;
mod sky;
mod system;
mod tauri;
mod usage;
mod updates;
mod welcome;

use leptos::prelude::*;
use welcome::{AuthState, Profile};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Page {
    DashboardManager,
    Projects,
    ImageStudio,
    Settings,
}

const PAGES: [(Page, &str, bool); 4] = [
    (Page::DashboardManager, "Dashboard Manager", true),
    (Page::Projects, "Projects", true),
    (Page::ImageStudio, "Image Studio", true),
    (Page::Settings, "Settings", true),
];

#[component]
fn App() -> impl IntoView {
    // Who is signed in. Nothing shows until we know, so the sign-in screen never flashes.
    let me = RwSignal::new(None::<Profile>);
    let auth = RwSignal::new(None::<AuthState>);

    let load = move || {
        leptos::task::spawn_local(async move {
            let state = tauri::call::<_, AuthState>("auth_state", &()).await.unwrap_or_default();
            if let Some(current) = state.current.clone().filter(|p| p.claude != "none") {
                me.set(Some(current));
            }
            auth.set(Some(state));
        });
    };
    load();
    let saver = settings::Saver::new();
    provide_context(saver);

    let sign_out = move || {
        leptos::task::spawn_local(async move {
            let _ = tauri::call::<_, ()>("sign_out", &()).await;
            me.set(None);
            auth.set(None);
            load();
        });
    };

    view! {
        {move || if saver.still_sky.get() {
            view! { <div class="sky" aria-hidden="true"></div> }.into_any()
        } else {
            view! { <sky::Sky /> }.into_any()
        }}
        {move || match (me.get(), auth.get()) {
            (Some(profile), _) => view! { <Main profile=profile on_sign_out=Callback::new(move |_: ()| sign_out()) /> }.into_any(),
            (None, Some(state)) => view! { <welcome::Welcome state=state on_done=Callback::new(move |p: Profile| me.set(Some(p))) /> }.into_any(),
            (None, None) => ().into_any(),
        }}
    }
}

/// Moving between pages from anywhere in the app.
#[derive(Clone, Copy)]
pub(crate) struct Nav {
    pub page: RwSignal<Page>,
    /// A message for Kepler to start on, sent once the Dashboard Manager is showing.
    pub kepler_ask: RwSignal<Option<String>>,
    /// A project to open once the Projects board is showing.
    pub open_project: RwSignal<Option<String>>,
}

impl Nav {
    /// Every new project is planned and set up with Kepler.
    pub fn plan_new_project(self) {
        self.kepler_ask.set(Some("I'd like to start a new project. Can you help me plan it and set it up?".into()));
        self.page.set(Page::DashboardManager);
    }

    pub fn open_project(self, id: String) {
        self.open_project.set(Some(id));
        self.page.set(Page::Projects);
    }
}

#[component]
fn Main(profile: Profile, on_sign_out: Callback<()>) -> impl IntoView {
    let page = RwSignal::new(Page::DashboardManager);
    provide_context(Nav { page, kepler_ask: RwSignal::new(None), open_project: RwSignal::new(None) });
    let menu_open = RwSignal::new(false);
    // A click anywhere else closes the profile menu.
    let outside = window_event_listener(leptos::ev::pointerdown, move |ev| {
        use wasm_bindgen::JsCast;
        let inside = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).is_some_and(|el| el.closest(".me").ok().flatten().is_some());
        if !inside {
            menu_open.set(false);
        }
    });
    on_cleanup(move || outside.remove());
    let updates = updates::Updates::watch();
    settings::load_look();
    pace::follow();
    let settings_profile = profile.clone();

    view! {
        <div class="app">
            <nav class="top-bar glass">
                <div class="brand">
                    <img src="assets/arcmin-logo.svg" alt="" />
                    <span>"Arcmin"</span>
                </div>
                <div class="tabs">
                    {PAGES
                        .iter()
                        .filter(|(p, _, _)| *p != Page::ImageStudio || tauri::has_image_studio())
                        .map(|&(p, label, ready)| {
                            view! {
                                <button
                                    class="tab"
                                    class:active=move || page.get() == p
                                    class:soon=!ready
                                    disabled=!ready
                                    title=if ready { "" } else { "Coming soon" }
                                    on:click=move |_| page.set(p)
                                >
                                    {label}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
                <div class="top-spacer"></div>
                <updates::UpdateButton updates=updates />
                <div class="me">
                    <button class="me-button" on:click=move |_| menu_open.update(|o| *o = !*o)>
                        <span class="avatar small">{profile.initials()}</span>
                        <span>{profile.first.clone()}</span>
                    </button>
                    <Show when=move || menu_open.get()>
                        <div class="me-menu glass">
                            <p class="me-name">{format!("{} {}", profile.first, profile.last)}</p>
                            <p class="me-detail">{profile.email.clone()}</p>
                            <button class="me-item" on:click=move |_| on_sign_out.run(())>"Sign out"</button>
                        </div>
                    </Show>
                </div>
            </nav>
            <main class="stage">
                // Kepler stays put while you look at other pages, so the conversation is kept.
                <div class="page-slot" style:display=move || if page.get() == Page::DashboardManager { "contents" } else { "none" }>
                    <kepler::DashboardManager />
                </div>
                // Image Studio stays put too, so a picture keeps painting while you look elsewhere.
                <div class="page-slot" style:display=move || if page.get() == Page::ImageStudio { "contents" } else { "none" }>
                    <images::ImageStudio />
                </div>
                {move || match page.get() {
                    Page::Projects => view! { <board::Board /> }.into_any(),
                    Page::Settings => view! { <settings::SettingsPage profile=settings_profile.clone() on_sign_out=on_sign_out /> }.into_any(),
                    _ => ().into_any(),
                }}
            </main>
            <usage::UsageBars />
            <updates::UpdatePrompt updates=updates />
        </div>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
