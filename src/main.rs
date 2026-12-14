mod kepler;
mod markdown;
mod sky;
mod tauri;
mod usage;

use leptos::prelude::*;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    DashboardManager,
    Projects,
    ImageStudio,
    Settings,
}

const PAGES: [(Page, &str, bool); 4] = [
    (Page::DashboardManager, "Dashboard Manager", true),
    (Page::Projects, "Projects", false),
    (Page::ImageStudio, "Image Studio", false),
    (Page::Settings, "Settings", false),
];

#[component]
fn App() -> impl IntoView {
    let page = RwSignal::new(Page::DashboardManager);

    view! {
        <sky::Sky />
        <div class="app">
            <nav class="top-bar glass">
                <div class="brand">
                    <img src="assets/logo.png" alt="" />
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
            </nav>
            <main class="stage">
                {move || match page.get() {
                    Page::DashboardManager => view! { <kepler::DashboardManager /> }.into_any(),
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
