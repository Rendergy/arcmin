//! The bridge to Arcmin's Rust backend (Tauri), through the `window.__TAURI__` object.

use serde::de::DeserializeOwned;
use serde::Serialize;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn invoke_js(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "event"], js_name = listen)]
    async fn listen_js(event: &str, handler: &Closure<dyn FnMut(JsValue)>) -> JsValue;
}

/// Is the page running inside the Arcmin app (and not in a plain browser)?
pub fn available() -> bool {
    let tauri = js_sys::Reflect::get(&js_sys::global(), &"__TAURI__".into());
    matches!(tauri, Ok(v) if !v.is_undefined())
}

/// Does Image Studio work on this computer? Its picture engine is only set up for Windows so far.
pub fn has_image_studio() -> bool {
    web_sys::window().and_then(|w| w.navigator().user_agent().ok()).is_some_and(|agent| agent.contains("Windows"))
}

/// Call a backend command. Errors come back as plain text.
pub async fn call<A: Serialize, R: DeserializeOwned>(cmd: &str, args: &A) -> Result<R, String> {
    if !available() {
        return Err("Arcmin's backend isn't connected".into());
    }
    let args = serde_wasm_bindgen::to_value(args).map_err(|e| e.to_string())?;
    match invoke_js(cmd, args).await {
        Ok(v) => serde_wasm_bindgen::from_value(v).map_err(|e| e.to_string()),
        Err(e) => Err(e.as_string().unwrap_or_else(|| format!("{e:?}"))),
    }
}

/// Listen to an event from the backend for as long as the app runs.
pub async fn listen<T: DeserializeOwned + 'static>(event: &str, mut f: impl FnMut(T) + 'static) {
    if !available() {
        return;
    }
    #[derive(serde::Deserialize)]
    struct Envelope<T> {
        payload: T,
    }
    let handler = Closure::<dyn FnMut(JsValue)>::new(move |v: JsValue| {
        if let Ok(env) = serde_wasm_bindgen::from_value::<Envelope<T>>(v) {
            f(env.payload);
        }
    });
    listen_js(event, &handler).await;
    handler.forget();
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = convertFileSrc)]
    fn convert_file_src_js(path: &str) -> String;
}

/// A web address the window can use to show a file Arcmin saved (like a project's picture).
pub fn file_url(path: &str) -> String {
    if available() {
        convert_file_src_js(path)
    } else {
        String::new()
    }
}

/// Like `listen`, but only while the component that calls it is on screen: after it closes,
/// events are ignored, so they never touch signals that are gone. Call it while building the
/// component (not from inside a task).
pub fn listen_here<T: DeserializeOwned + 'static>(event: &'static str, mut f: impl FnMut(T) + 'static) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let alive = Arc::new(AtomicBool::new(true));
    let flag = alive.clone();
    leptos::prelude::on_cleanup(move || flag.store(false, Ordering::Relaxed));
    leptos::task::spawn_local(async move {
        listen(event, move |v: T| {
            if alive.load(Ordering::Relaxed) {
                f(v)
            }
        })
        .await;
    });
}
