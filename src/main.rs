mod board;
mod kepler;
mod markdown;
mod project;
mod sky;
mod tauri;
mod usage;
mod welcome;

use leptos::prelude::*;
use welcome::{AuthState, Profile};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    DashboardManager,
    Projects,
    ImageStudio,
    Settings,
}

const PAGES: [(Page, &str, bool); 4] = [
    (Page::DashboardManager, "Dashboard Manager", true),
    (Page::Projects, "Projects", true),
    (Page::ImageStudio, "Image Studio", false),
    (Page::Settings, "Settings", false),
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

    let sign_out = move || {
        leptos::task::spawn_local(async move {
            let _ = tauri::call::<_, ()>("sign_out", &()).await;
            me.set(None);
            auth.set(None);
            load();
        });
    };

    view! {
        <sky::Sky />
        {move || match (me.get(), auth.get()) {
            (Some(profile), _) => view! { <Main profile=profile on_sign_out=Callback::new(move |_: ()| sign_out()) /> }.into_any(),
            (None, Some(state)) => view! { <welcome::Welcome state=state on_done=Callback::new(move |p: Profile| me.set(Some(p))) /> }.into_any(),
            (None, None) => ().into_any(),
        }}
    }
}

#[component]
fn Main(profile: Profile, on_sign_out: Callback<()>) -> impl IntoView {
    let page = RwSignal::new(Page::DashboardManager);
    let menu_open = RwSignal::new(false);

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
                {move || match page.get() {
                    Page::DashboardManager => view! { <kepler::DashboardManager /> }.into_any(),
                    Page::Projects => view! { <board::Board /> }.into_any(),
                    _ => view! { <div class="soon-page">"Coming soon"</div> }.into_any(),
                }}
            </main>
            <usage::UsageBars />
        </div>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
