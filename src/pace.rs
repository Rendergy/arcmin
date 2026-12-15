//! How often the animated backgrounds redraw: never while Arcmin is minimized, at most 60 times a
//! second otherwise, and 20 while the picture engine paints, so the painter gets the graphics card.

use std::cell::Cell;

use serde::Deserialize;

use crate::tauri;

thread_local! {
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
    static PAINTING: Cell<bool> = const { Cell::new(false) };
}

/// Mark the page, so its CSS animations rest too.
fn mark(class: &str, on: bool) {
    if let Some(root) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.document_element()) {
        let _ = root.class_list().toggle_with_force(class, on);
    }
}

fn set_hidden(on: bool) {
    HIDDEN.with(|c| c.set(on));
    mark("window-hidden", on);
}

fn set_painting(on: bool) {
    PAINTING.with(|c| c.set(on));
    mark("engine-busy", on);
}

/// Whether a loop that last drew at `last` should draw now (times in milliseconds).
pub fn due(last: &mut f64, now: f64) -> bool {
    if HIDDEN.with(Cell::get) {
        return false;
    }
    let fps = if PAINTING.with(Cell::get) { 20.0 } else { 60.0 };
    // A little slack, so a 60 Hz screen still draws every frame.
    if now - *last < 1000.0 / fps - 2.0 {
        return false;
    }
    *last = now;
    true
}

#[derive(Deserialize)]
struct WindowState {
    hidden: bool,
}

#[derive(Deserialize)]
struct Engine {
    busy: bool,
}

/// Follow the window and the picture engine for the rest of the app's life.
pub fn follow() {
    leptos::task::spawn_local(async move {
        if let Ok(hidden) = tauri::call::<_, bool>("window_minimized", &()).await {
            set_hidden(hidden);
        }
    });
    leptos::task::spawn_local(async move {
        tauri::listen::<WindowState>("window-state", |s| set_hidden(s.hidden)).await;
    });
    leptos::task::spawn_local(async move {
        tauri::listen::<Engine>("engine", |e| set_painting(e.busy)).await;
    });
}
