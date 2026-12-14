//! The 5-hour and weekly usage bars, always visible at the bottom of the window.

use leptos::prelude::*;
use serde::Deserialize;

use crate::tauri;

#[derive(Clone, Copy, Deserialize, Default, PartialEq)]
pub struct Window {
    pub used: f64,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Copy, Deserialize, Default, PartialEq)]
pub struct Usage {
    pub five: Option<Window>,
    pub week: Option<Window>,
}

fn now_secs() -> f64 {
    js_sys::Date::now() / 1000.0
}

/// "resets in 2h 14m", "resets in 3d 4h", or nothing if unknown.
fn resets_text(resets_at: Option<i64>, now: f64) -> String {
    let Some(at) = resets_at else { return String::new() };
    let left = (at as f64 - now).max(0.0) as i64;
    let (d, h, m) = (left / 86_400, (left % 86_400) / 3_600, (left % 3_600) / 60);
    if left == 0 {
        "resets now".into()
    } else if d > 0 {
        format!("resets in {d}d {h}h")
    } else if h > 0 {
        format!("resets in {h}h {m}m")
    } else {
        format!("resets in {m}m")
    }
}

#[component]
pub fn UsageBars() -> impl IntoView {
    let usage = RwSignal::new(Usage::default());
    let now = RwSignal::new(now_secs());

    leptos::task::spawn_local(async move {
        if let Ok(last) = tauri::call::<_, Usage>("usage_now", &()).await {
            usage.set(last);
        }
        tauri::listen::<Usage>("usage", move |u| {
            usage.update(|cur| {
                if u.five.is_some() {
                    cur.five = u.five;
                }
                if u.week.is_some() {
                    cur.week = u.week;
                }
            })
        })
        .await;
    });
    set_interval(move || now.set(now_secs()), std::time::Duration::from_secs(30));

    let bar = move |label: &'static str, class: &'static str, pick: fn(&Usage) -> Option<Window>| {
        let window = move || {
            pick(&usage.get()).map(|w| {
                // A window whose reset time has passed is empty again until the next report.
                if w.resets_at.is_some_and(|at| (at as f64) < now.get()) {
                    Window { used: 0.0, resets_at: None }
                } else {
                    w
                }
            })
        };
        let width = move || format!("width:{:.1}%", window().map(|w| w.used.clamp(0.0, 100.0)).unwrap_or(0.0));
        let percent = move || window().map(|w| format!("{:.0}%", w.used)).unwrap_or_else(|| "\u{2014}".into());
        let resets = move || window().map(|w| resets_text(w.resets_at, now.get())).unwrap_or_default();
        view! {
            <div class=format!("usage {class}")>
                <span class="usage-label">{label}</span>
                <div class="usage-track">
                    <div class="usage-fill" style=width></div>
                </div>
                <span class="usage-percent">{percent}</span>
                <span class="usage-resets">{resets}</span>
            </div>
        }
    };

    view! {
        <footer class="usage-bar glass">
            {bar("5-hour", "five", |u| u.five)}
            <div class="usage-divider"></div>
            {bar("Weekly", "week", |u| u.week)}
        </footer>
    }
}
