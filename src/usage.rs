//! The 5-hour and weekly usage bars, always visible at the bottom of the window, with one more
//! for each model that has its own weekly limit.

use leptos::prelude::*;
use serde::Deserialize;

use crate::tauri;

#[derive(Clone, Copy, Deserialize, Default, PartialEq)]
pub struct Window {
    pub used: f64,
    pub resets_at: Option<i64>,
}

/// A weekly limit that only counts one model, like Fable.
#[derive(Clone, Deserialize, Default, PartialEq)]
pub struct ModelWindow {
    pub name: String,
    pub used: f64,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Deserialize, Default, PartialEq)]
pub struct Usage {
    pub five: Option<Window>,
    pub week: Option<Window>,
    #[serde(default)]
    pub models: Vec<ModelWindow>,
    /// When Claude last gave these numbers.
    #[serde(default)]
    pub checked_at: Option<i64>,
}

/// Usage is checked every minute, so numbers older than this missed a few checks in a row.
const OLD_AFTER_SECS: f64 = 180.0;

/// "Updated 12m ago" when the numbers are out of date, or nothing while they are current.
fn old_text(usage: &Usage, now: f64) -> Option<String> {
    if usage.five.is_none() && usage.week.is_none() {
        return None;
    }
    let Some(at) = usage.checked_at else { return Some("May be out of date".into()) };
    let age = now - at as f64;
    if age <= OLD_AFTER_SECS {
        return None;
    }
    let mins = (age / 60.0) as i64;
    Some(match mins {
        0..=59 => format!("Updated {mins}m ago"),
        60..=1439 => format!("Updated {}h ago", mins / 60),
        _ => format!("Updated {}d ago", mins / 1440),
    })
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
            now.set(now_secs());
            usage.set(u);
        })
        .await;
    });
    set_interval(move || now.set(now_secs()), std::time::Duration::from_secs(30));

    let old = Memo::new(move |_| usage.with(|u| old_text(u, now.get())));
    let models = Memo::new(move |_| usage.with(|u| u.models.iter().map(|m| m.name.clone()).collect::<Vec<_>>()));

    view! {
        <footer class="usage-bar glass" class:old=move || old.get().is_some()>
            <Bar label="5-hour" class="five" title="Your 5-hour limit" now window=Signal::derive(move || usage.with(|u| u.five)) />
            <div class="usage-divider"></div>
            <Bar label="Weekly" class="week" title="Your weekly limit, all models together" now window=Signal::derive(move || usage.with(|u| u.week)) />
            <For each=move || models.get() key=|name| name.clone() let:name>
                <div class="usage-divider"></div>
                <Bar
                    label=format!("{name} weekly")
                    class="model"
                    title=format!("Your weekly limit for {name} only")
                    now
                    window=Signal::derive(move || {
                        usage.with(|u| u.models.iter().find(|m| m.name == name).map(|m| Window { used: m.used, resets_at: m.resets_at }))
                    })
                />
            </For>
            {move || old.get().map(|text| view! {
                <span class="usage-old" title="Arcmin couldn't get newer numbers from Claude. It keeps trying every minute.">{text}</span>
            })}
        </footer>
    }
}

/// One limit: its name, how full it is, and when it resets.
#[component]
fn Bar(
    #[prop(into)] label: String,
    class: &'static str,
    #[prop(into)] title: String,
    now: RwSignal<f64>,
    window: Signal<Option<Window>>,
) -> impl IntoView {
    // Once the reset time has passed the old number is wrong, and the new one isn't known until the next check.
    let reset = move || window.get().and_then(|w| w.resets_at).is_some_and(|at| (at as f64) < now.get());
    let used = move || window.get().filter(|_| !reset()).map(|w| w.used.ceil());
    let width = move || format!("width:{:.0}%", used().unwrap_or(0.0).clamp(0.0, 100.0));
    let percent = move || used().map(|p| format!("{p:.0}%")).unwrap_or_else(|| "\u{2014}".into());
    let resets = move || {
        if reset() {
            "just reset".to_string()
        } else {
            window.get().map(|w| resets_text(w.resets_at, now.get())).unwrap_or_default()
        }
    };
    let hover = move || format!("{title}: {} used, {}", percent(), resets());
    view! {
        <div class=format!("usage {class}") title=hover>
            <span class="usage-label">{label}</span>
            <div class="usage-track">
                <div class="usage-fill" style=width></div>
            </div>
            <span class="usage-percent">{percent}</span>
            <span class="usage-resets">{resets}</span>
        </div>
    }
}
