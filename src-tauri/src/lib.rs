mod kepler;

use kepler::{Kepler, Usage};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
fn kepler_send(app: AppHandle, kepler: State<'_, Kepler>, text: String) -> Result<(), String> {
    kepler.send(&app, &text)
}

#[tauri::command]
fn kepler_stop(kepler: State<'_, Kepler>) {
    kepler.stop();
}

#[tauri::command]
fn usage_now(app: AppHandle) -> Usage {
    kepler::last_usage(&app)
}

/// Open a web link in the user's browser instead of inside Arcmin's window.
#[tauri::command]
fn open_link(app: AppHandle, url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only web links can be opened".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(Kepler::default())
        .invoke_handler(tauri::generate_handler![kepler_send, kepler_stop, usage_now, open_link])
        .run(tauri::generate_context!())
        .expect("Arcmin couldn't start");
}
