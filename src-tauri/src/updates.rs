//! New versions of Arcmin. The newest one is described by `latest.json` in Arcmin's GitHub
//! releases: its version, what's new, and the download for each kind of computer. Every download is
//! signed with Arcmin's own key, and one that isn't is refused.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::helpers::Helpers;

#[derive(Default)]
pub struct Updates {
    /// The newer version found by the last check.
    found: Mutex<Option<Update>>,
}

#[derive(Serialize)]
pub struct UpdateInfo {
    version: String,
    current: String,
    /// What's new, as a Markdown list.
    notes: String,
}

#[derive(Serialize, Clone)]
struct Progress {
    have: u64,
    total: Option<u64>,
}

/// Is there a newer Arcmin?
pub async fn check(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    let mut builder = app.updater_builder();
    // Development builds can look somewhere else, to try an update before it's out.
    if cfg!(debug_assertions) {
        if let Some(url) = std::env::var("ARCMIN_UPDATE_URL").ok().and_then(|u| u.parse().ok()) {
            builder = builder.endpoints(vec![url]).map_err(|e| e.to_string())?;
        }
    }
    let found = builder.build().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let info = found.as_ref().map(|u| UpdateInfo {
        version: u.version.clone(),
        current: u.current_version.clone(),
        notes: u.body.clone().unwrap_or_default(),
    });
    *app.state::<Updates>().found.lock().unwrap() = found;
    Ok(info)
}

/// Helpers in the middle of something, who would be cut off by an update.
pub fn helpers_working(app: &AppHandle) -> usize {
    app.state::<Helpers>().working()
}

/// Download and install the version found by the last check, then open it. The `update` event says
/// how the download is going. On Windows the installer closes Arcmin and opens the new one.
pub async fn install(app: &AppHandle) -> Result<(), String> {
    let update = app.state::<Updates>().found.lock().unwrap().clone().ok_or("There's no update to install.")?;
    let mut have = 0;
    let bytes = update
        .download(
            |chunk, total| {
                have += chunk as u64;
                let _ = app.emit("update", Progress { have, total });
            },
            || {},
        )
        .await
        .map_err(|e| {
            eprintln!("update download: {e}");
            "The update didn't download. Check your internet connection, then try again.".to_string()
        })?;
    update.install(bytes).map_err(|e| {
        eprintln!("update install: {e}");
        "The update didn't install. Try again, or download it from Arcmin's page.".to_string()
    })?;
    app.restart()
}
