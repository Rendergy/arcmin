mod helpers;
mod kepler;
mod profiles;
mod projects;
mod starchart;

use helpers::{Chat, Helper, HelperView, Helpers};
use kepler::{Kepler, Usage};
use profiles::{AuthState, ClaudeLink, ClaudeStatus, Profile, Profiles};
use projects::{Kind, OpenWindow, Project, Projects, Stage, Trust};
use starchart::{StarChart, SystemView};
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
fn profile_start(app: AppHandle, profiles: State<'_, Profiles>, kepler: State<'_, Kepler>, first: String, last: String, email: String, phone: String, remember: bool) -> Result<Profile, String> {
    let profile = profiles.start(&app, &first, &last, &email, &phone, remember)?;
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
fn sign_out(app: AppHandle, profiles: State<'_, Profiles>, kepler: State<'_, Kepler>, helpers: State<'_, Helpers>) -> Result<(), String> {
    kepler.reset();
    helpers.stop_all();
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

// ---------- Inside a project ----------

/// Give a project a folder: a new one in Documents/Arcmin Projects, or one the user picks.
#[tauri::command]
async fn project_folder(app: AppHandle, id: String, pick: bool) -> Result<Option<Project>, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let projects = app.state::<Projects>();
        let project = projects.get(&app, &id)?;
        let folder = if pick {
            use tauri_plugin_dialog::DialogExt;
            let Some(chosen) = app.dialog().file().set_title("Pick your project's folder").blocking_pick_folder() else {
                return Ok(None);
            };
            chosen.into_path().map_err(|_| "Couldn't open that folder.".to_string())?
        } else {
            projects::new_folder(&app, &project.name)?
        };
        projects.set_folder(&app, &id, &folder).map(Some)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn project_trust(app: AppHandle, projects: State<'_, Projects>, helpers: State<'_, Helpers>, id: String, trust: Trust) -> Result<Project, String> {
    let project = projects.set_trust(&app, &id, trust)?;
    helpers.set_mode(&id, trust.mode());
    Ok(project)
}

/// Show the project's folder in the file explorer.
#[tauri::command]
fn project_show_folder(app: AppHandle, projects: State<'_, Projects>, id: String) -> Result<(), String> {
    let folder = projects.get(&app, &id)?.folder.ok_or("This project has no folder yet.")?;
    app.opener().open_path(folder, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn helpers_list(app: AppHandle, helpers: State<'_, Helpers>, project: String) -> Result<Vec<HelperView>, String> {
    helpers.list(&app, &project)
}

#[tauri::command]
fn helper_add(app: AppHandle, helpers: State<'_, Helpers>, project: String, specialty: Option<String>) -> Result<Helper, String> {
    helpers.add(&app, &project, specialty)
}

#[tauri::command]
fn helper_remove(app: AppHandle, helpers: State<'_, Helpers>, project: String, helper: String) -> Result<(), String> {
    helpers.remove(&app, &project, &helper)
}

#[tauri::command]
fn helper_chat(app: AppHandle, helpers: State<'_, Helpers>, project: String, helper: String) -> Result<Chat, String> {
    helpers.chat(&app, &project, &helper)
}

#[tauri::command]
async fn helper_send(app: AppHandle, project: String, helper: String, text: String) -> Result<(), String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || app.state::<Helpers>().send(&app, &project, &helper, &text))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn helper_answer(app: AppHandle, helpers: State<'_, Helpers>, project: String, helper: String, request: String, allow: bool, always: bool) -> Result<(), String> {
    helpers.answer(&app, &project, &helper, &request, allow, always)
}

#[tauri::command]
fn helper_stop(app: AppHandle, helpers: State<'_, Helpers>, project: String, helper: String) {
    helpers.stop(&app, &project, &helper);
}

// ---------- The solar system ----------

#[tauri::command]
fn system_get(app: AppHandle, chart: State<'_, StarChart>, project: String) -> Result<SystemView, String> {
    chart.get(&app, &project)
}

/// The user's answer to a rocket. Saying yes sends the idea back to its helper as a message.
#[tauri::command]
fn suggestion_answer(app: AppHandle, chart: State<'_, StarChart>, project: String, id: String, yes: bool) -> Result<Option<(String, String)>, String> {
    chart.answer(&app, &project, &id, yes)
}

#[tauri::command]
fn suggestions_offer(app: AppHandle, chart: State<'_, StarChart>, project: String, on: bool) -> Result<(), String> {
    chart.set_offer(&app, &project, on)
}

/// Run as the Star Chart tool server for one helper, instead of opening Arcmin's window.
pub fn star_chart_server(args: &[String]) {
    starchart::serve(args);
}

/// Run as Kepler's tool server (setting up new projects), instead of opening Arcmin's window.
pub fn kepler_tools_server(args: &[String]) {
    starchart::serve_kepler(args);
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
        .plugin(tauri_plugin_dialog::init())
        .manage(Kepler::default())
        .manage(Profiles::default())
        .manage(Projects::default())
        .manage(Helpers::default())
        .manage(StarChart::default())
        .invoke_handler(tauri::generate_handler![
            kepler_send,
            kepler_stop,
            usage_now,
            auth_state,
            profile_start,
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
            project_folder,
            project_trust,
            project_show_folder,
            helpers_list,
            helper_add,
            helper_remove,
            helper_chat,
            helper_send,
            helper_answer,
            helper_stop,
            system_get,
            suggestion_answer,
            suggestions_offer,
            open_link
        ])
        .run(tauri::generate_context!())
        .expect("Arcmin couldn't start");
}
