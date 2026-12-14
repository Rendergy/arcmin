mod kepler;
mod profiles;
mod projects;

use kepler::{Kepler, Usage};
use profiles::{AuthState, ClaudeLink, ClaudeStatus, Profile, Profiles};
use projects::{Kind, OpenWindow, Project, Projects, Stage};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

// ---------- Kepler ----------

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

// ---------- Signing in ----------
// Network calls and Claude checks run off the window's thread so the screen never freezes.

#[tauri::command]
fn auth_state(app: AppHandle, profiles: State<'_, Profiles>) -> Result<AuthState, String> {
    profiles.state(&app)
}

#[tauri::command]
fn profile_start(app: AppHandle, profiles: State<'_, Profiles>, first: String, last: String, email: String, phone: String) -> Result<Profile, String> {
    profiles.start(&app, &first, &last, &email, &phone)
}

#[tauri::command]
async fn code_send(app: AppHandle, id: String, via: String) -> Result<(), String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || app.state::<Profiles>().send_code(&app, &id, &via))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn code_verify(app: AppHandle, id: String, code: String, remember: bool) -> Result<Profile, String> {
    use tauri::Manager;
    let result = tauri::async_runtime::spawn_blocking(move || {
        let profile = app.state::<Profiles>().verify_code(&app, &id, &code, remember)?;
        app.state::<Kepler>().reset();
        Ok(profile)
    });
    result.await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn code_skip(app: AppHandle, profiles: State<'_, Profiles>, kepler: State<'_, Kepler>, id: String, remember: bool) -> Result<Profile, String> {
    let profile = profiles.skip_code(&app, &id, remember)?;
    kepler.reset();
    Ok(profile)
}

#[tauri::command]
async fn profile_continue(app: AppHandle, id: String) -> Result<Profile, String> {
    use tauri::Manager;
    let result = tauri::async_runtime::spawn_blocking(move || {
        let profile = app.state::<Profiles>().continue_as(&app, &id)?;
        app.state::<Kepler>().reset();
        Ok(profile)
    });
    result.await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn sign_out(app: AppHandle, profiles: State<'_, Profiles>, kepler: State<'_, Kepler>) -> Result<(), String> {
    kepler.reset();
    profiles.sign_out(&app)
}

#[tauri::command]
fn profile_forget(app: AppHandle, profiles: State<'_, Profiles>, id: String) -> Result<(), String> {
    profiles.forget(&app, &id)
}

// ---------- Claude for each profile ----------

#[tauri::command]
async fn claude_status(app: AppHandle, own: bool) -> Result<ClaudeStatus, String> {
    tauri::async_runtime::spawn_blocking(move || profiles::claude_status(&app, own)).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn claude_use_shared(app: AppHandle, profiles: State<'_, Profiles>, kepler: State<'_, Kepler>) -> Result<Profile, String> {
    kepler.reset();
    profiles.set_claude(&app, ClaudeLink::Shared)
}

#[tauri::command]
fn claude_sign_in(app: AppHandle, kepler: State<'_, Kepler>) -> Result<(), String> {
    kepler.reset();
    profiles::claude_sign_in(&app)
}

// ---------- Projects ----------

#[tauri::command]
fn projects_list(app: AppHandle, projects: State<'_, Projects>) -> Result<Vec<Project>, String> {
    projects.list(&app)
}

#[tauri::command]
fn project_create(app: AppHandle, projects: State<'_, Projects>, name: String, kind: Kind) -> Result<Project, String> {
    projects.create(&app, &name, kind)
}

#[tauri::command]
fn project_rename(app: AppHandle, projects: State<'_, Projects>, id: String, name: String) -> Result<Vec<Project>, String> {
    projects.rename(&app, &id, &name)
}

#[tauri::command]
fn project_move(app: AppHandle, projects: State<'_, Projects>, id: String, stage: Stage, before: Option<String>) -> Result<Vec<Project>, String> {
    projects.move_to(&app, &id, stage, before.as_deref())
}

#[tauri::command]
fn project_remove(app: AppHandle, projects: State<'_, Projects>, id: String) -> Result<Vec<Project>, String> {
    projects.remove(&app, &id)
}

// Pictures take a moment, so they run off the window's thread.

#[tauri::command]
async fn windows_open() -> Result<Vec<OpenWindow>, String> {
    tauri::async_runtime::spawn_blocking(projects::open_windows).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn project_capture(app: AppHandle, id: String, window: u32) -> Result<Vec<Project>, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || app.state::<Projects>().capture(&app, &id, window)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn projects_refresh_shots(app: AppHandle) -> Result<Vec<Project>, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || app.state::<Projects>().refresh_shots(&app)).await.map_err(|e| e.to_string())?
}

// ---------- Small things ----------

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
        .manage(Profiles::default())
        .manage(Projects::default())
        .invoke_handler(tauri::generate_handler![
            kepler_send,
            kepler_stop,
            usage_now,
            auth_state,
            profile_start,
            code_send,
            code_verify,
            code_skip,
            profile_continue,
            sign_out,
            profile_forget,
            claude_status,
            claude_use_shared,
            claude_sign_in,
            projects_list,
            project_create,
            project_rename,
            project_move,
            project_remove,
            windows_open,
            project_capture,
            projects_refresh_shots,
            open_link
        ])
        .run(tauri::generate_context!())
        .expect("Arcmin couldn't start");
}
