mod helpers;
mod images;
mod kepler;
mod models;
mod drawing;
mod mockups;
mod painter;
mod pictures;
mod copies;
mod profiles;
mod projects;
mod settings;
mod setup;
mod starchart;
mod updates;

use helpers::{Chat, Helper, HelperView, Helpers};
use images::{Images, Picture};
use settings::Settings;
use kepler::{Kepler, Usage};
use profiles::{AuthState, ClaudeLink, ClaudeStatus, Profile, Profiles};
use projects::{Kind, OpenWindow, Project, Projects, Stage, Trust};
use starchart::{StarChart, SystemView};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;

// ---------- Kepler ----------

#[tauri::command]
async fn kepler_send(app: AppHandle, text: String, pictures: Option<Vec<String>>) -> Result<Vec<String>, String> {
    use tauri::Manager;
    // Shrinking big pictures takes a moment: off the main thread.
    tauri::async_runtime::spawn_blocking(move || {
        let pictures = pictures::prepare(&app, &pictures.unwrap_or_default())?;
        kepler::log(&app, kepler::Entry { pictures: pictures.paths.clone(), ..kepler::Entry::new("you", text.clone()) });
        app.state::<Kepler>().send(&app, pictures.content(&text))?;
        Ok(pictures.paths)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn kepler_answer(app: AppHandle, kepler: State<'_, Kepler>, request: String, allow: bool, always: bool) -> Result<(), String> {
    kepler.answer(&app, &request, allow, always)
}

/// Kepler forgets the conversation so far (Claude Code's /clear).
#[tauri::command]
fn kepler_reset(app: AppHandle, kepler: State<'_, Kepler>) {
    kepler.fresh(&app);
}

/// How much Kepler may do without asking: saved, and applied right away.
#[tauri::command]
fn kepler_trust(app: AppHandle, kepler: State<'_, Kepler>, trust: Trust) -> Result<(), String> {
    let mut s = settings::get(&app);
    s.kepler_trust = trust;
    settings::set(&app, s)?;
    kepler.set_mode(trust.mode());
    Ok(())
}

/// Kepler's saved chat, to show after a restart.
#[tauri::command]
fn kepler_chat(app: AppHandle) -> Vec<kepler::Entry> {
    kepler::chat(&app)
}

/// Kepler's past chats, one for each time Arcmin was opened, newest first.
#[tauri::command]
fn kepler_history(app: AppHandle) -> Vec<kepler::PastChat> {
    kepler::history(&app)
}

/// Everything said in one past chat.
#[tauri::command]
fn kepler_history_chat(app: AppHandle, id: String) -> Result<Vec<kepler::Entry>, String> {
    kepler::history_chat(&app, &id)
}

#[tauri::command]
fn kepler_stop(kepler: State<'_, Kepler>) {
    kepler.stop();
}

/// Whether the window is minimized right now (the animations rest while it is).
#[tauri::command]
fn window_minimized(window: tauri::Window) -> bool {
    window.is_minimized().unwrap_or(false)
}

#[tauri::command]
fn usage_now(app: AppHandle) -> Usage {
    kepler::refresh_usage(&app);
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

/// Are the programs Arcmin needs on this computer?
#[tauri::command]
async fn setup_look(app: AppHandle) -> Result<setup::SetupState, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<setup::Setup>().look()).await.map_err(|e| e.to_string())
}

/// Install what's missing. The "setup" event reports how it goes.
#[tauri::command]
async fn setup_start(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || setup::start(&app)).await.map_err(|e| e.to_string())
}

// ---------- Updates ----------

#[tauri::command]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
async fn update_check(app: AppHandle) -> Result<Option<updates::UpdateInfo>, String> {
    updates::check(&app).await
}

#[tauri::command]
fn update_helpers_working(app: AppHandle) -> usize {
    updates::helpers_working(&app)
}

#[tauri::command]
async fn update_install(app: AppHandle) -> Result<(), String> {
    updates::install(&app).await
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
async fn helper_remove(app: AppHandle, project: String, helper: String) -> Result<(), String> {
    use tauri::Manager;
    // Their copy is merged and removed first, which can take a moment.
    tauri::async_runtime::spawn_blocking(move || app.state::<Helpers>().remove(&app, &project, &helper))
        .await
        .map_err(|e| e.to_string())?
}

/// A job from the Jobs menu in a helper's chat.
#[tauri::command]
async fn helper_job(app: AppHandle, project: String, helper: String, job: String) -> Result<(), String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || app.state::<Helpers>().job(&app, &project, &helper, &job))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn helper_chat(app: AppHandle, helpers: State<'_, Helpers>, project: String, helper: String, last: Option<usize>) -> Result<Chat, String> {
    let chat = helpers.chat(&app, &project, &helper)?;
    Ok(match last {
        Some(last) => chat.newest(last),
        None => chat,
    })
}

#[tauri::command]
async fn helper_send(app: AppHandle, project: String, helper: String, text: String, pictures: Option<Vec<String>>) -> Result<(), String> {
    use tauri::Manager;
    let pictures = pictures.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || app.state::<Helpers>().send(&app, &project, &helper, &text, &pictures))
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

// ---------- Settings ----------

#[derive(serde::Serialize)]
struct SettingsView {
    #[serde(flatten)]
    settings: Settings,
    /// Where new project folders go, spelled out.
    projects_folder_shown: String,
}

fn settings_view(app: &AppHandle, settings: Settings) -> SettingsView {
    let shown = settings
        .projects_folder
        .clone()
        .or_else(|| projects::default_projects_folder(app).ok().map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_default();
    SettingsView { settings, projects_folder_shown: shown }
}

/// The Claude models to offer: the last list Claude Code gave.
#[tauri::command]
fn models_list(app: AppHandle) -> Vec<models::Model> {
    models::list(&app)
}

/// Ask Claude Code for its models now.
#[tauri::command]
async fn models_refresh(app: AppHandle) -> Vec<models::Model> {
    let fallback = app.clone();
    tauri::async_runtime::spawn_blocking(move || models::refresh(&app)).await.unwrap_or_else(|_| models::list(&fallback))
}

#[tauri::command]
fn settings_get(app: AppHandle) -> SettingsView {
    settings_view(&app, settings::get(&app))
}

/// Save settings. Kepler and resting helpers restart on their next message (their conversations
/// carry on), so a new model or effort applies right away.
#[tauri::command]
fn settings_set(app: AppHandle, kepler: State<'_, Kepler>, helpers: State<'_, Helpers>, settings: Settings) -> Result<SettingsView, String> {
    let before = settings::get(&app);
    let saved = settings::set(&app, settings)?;
    if saved.chat_history < before.chat_history {
        kepler::prune_history(&app);
    }
    if (before.kepler_model, before.kepler_effort, before.own_connectors, before.compact_at.clone()) != (saved.kepler_model.clone(), saved.kepler_effort.clone(), saved.own_connectors, saved.compact_at.clone()) {
        kepler.stop();
    }
    if (before.helper_model, before.helper_effort, before.own_connectors, before.compact_at) != (saved.helper_model.clone(), saved.helper_effort.clone(), saved.own_connectors, saved.compact_at.clone()) {
        helpers.stop_idle();
    }
    Ok(settings_view(&app, saved))
}

#[tauri::command]
async fn settings_pick_projects_folder(app: AppHandle) -> Result<Option<SettingsView>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let Some(chosen) = app.dialog().file().set_title("Where should new projects go?").blocking_pick_folder() else {
            return Ok(None);
        };
        let folder = chosen.into_path().map_err(|_| "Couldn't open that folder.".to_string())?;
        let mut s = settings::get(&app);
        s.projects_folder = Some(folder.to_string_lossy().into_owned());
        settings::set(&app, s).map(|s| Some(settings_view(&app, s)))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Pick another folder Kepler and helpers may use.
#[tauri::command]
async fn settings_add_folder(app: AppHandle) -> Result<Option<SettingsView>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let Some(chosen) = app.dialog().file().set_title("Which folder can Kepler and helpers also use?").blocking_pick_folder() else {
            return Ok(None);
        };
        let folder = chosen.into_path().map_err(|_| "Couldn't open that folder.".to_string())?;
        let mut s = settings::get(&app);
        s.extra_folders.push(folder.to_string_lossy().into_owned());
        settings::set(&app, s).map(|s| Some(settings_view(&app, s)))
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- Image Studio ----------

#[tauri::command]
fn images_status(app: AppHandle, images: State<'_, Images>) -> Result<images::Status, String> {
    images.status(&app)
}

#[tauri::command]
fn images_download(app: AppHandle, images: State<'_, Images>) -> Result<(), String> {
    images.download(&app)
}

#[tauri::command]
fn images_pause(images: State<'_, Images>) {
    images.pause_download();
}

#[tauri::command]
fn images_remove_model(app: AppHandle, images: State<'_, Images>) -> Result<(), String> {
    images.remove_model(&app)
}

#[tauri::command]
fn images_list(app: AppHandle, images: State<'_, Images>) -> Result<Vec<Picture>, String> {
    images.list(&app)
}

#[tauri::command]
fn image_make(app: AppHandle, images: State<'_, Images>, prompt: String, width: u32, height: u32, seed: Option<i64>) -> Result<(), String> {
    images.make(&app, &prompt, width, height, seed)
}

#[tauri::command]
fn image_stop(images: State<'_, Images>) {
    images.stop_making();
}

#[tauri::command]
fn image_delete(app: AppHandle, images: State<'_, Images>, id: String) -> Result<(), String> {
    images.delete(&app, &id)
}

/// Show a picture (or, with no id, the pictures folder) in the file explorer.
#[tauri::command]
fn image_show(app: AppHandle, images: State<'_, Images>, id: Option<String>) -> Result<(), String> {
    match id {
        Some(id) => app.opener().reveal_item_in_dir(images.path_of(&app, &id)?).map_err(|e| e.to_string()),
        None => {
            let folder = images.status(&app)?;
            let folder = serde_json::to_value(folder).ok().and_then(|v| v["folder"].as_str().map(str::to_string)).unwrap_or_default();
            app.opener().open_path(folder, None::<&str>).map_err(|e| e.to_string())
        }
    }
}

/// Save a copy of a picture wherever the user picks.
#[tauri::command]
async fn image_save_copy(app: AppHandle, id: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        use tauri_plugin_dialog::DialogExt;
        let from = app.state::<Images>().path_of(&app, &id)?;
        let Some(to) = app.dialog().file().set_title("Save a copy").set_file_name("arcmin-picture.png").add_filter("Picture", &["png"]).blocking_save_file() else {
            return Ok(false);
        };
        let to = to.into_path().map_err(|_| "Couldn't save there.".to_string())?;
        std::fs::copy(from, to).map(|_| true).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn image_polish(app: AppHandle, idea: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || images::polish(&app, &idea)).await.map_err(|e| e.to_string())?
}

// ---------- Design Mockups ----------

#[tauri::command]
fn mockups_list(app: AppHandle, mockups: State<'_, mockups::Mockups>, project: String) -> Result<Vec<mockups::MockupSet>, String> {
    mockups.list(&app, &project)
}

#[tauri::command]
fn mockup_pick(app: AppHandle, mockups: State<'_, mockups::Mockups>, project: String, set: String, index: Option<usize>) -> Result<(), String> {
    mockups.pick(&app, &project, &set, index)
}

#[tauri::command]
fn mockup_use_favorite(app: AppHandle, mockups: State<'_, mockups::Mockups>, project: String, set: String) -> Result<(), String> {
    mockups.use_favorite(&app, &project, &set)
}

#[tauri::command]
fn mockup_reject(app: AppHandle, mockups: State<'_, mockups::Mockups>, project: String, set: String) -> Result<(), String> {
    mockups.reject(&app, &project, &set)
}

#[tauri::command]
fn mockup_resume(app: AppHandle, mockups: State<'_, mockups::Mockups>, project: String, set: String) -> Result<(), String> {
    mockups.resume(&app, &project, &set)
}

#[tauri::command]
fn mockup_skip(app: AppHandle, mockups: State<'_, mockups::Mockups>, project: String, set: String) -> Result<(), String> {
    mockups.skip(&app, &project, &set)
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
    setup::widen_path();
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::Updates::default())
        .manage(Kepler::default())
        .manage(Profiles::default())
        .manage(setup::Setup::default())
        .manage(Projects::default())
        .manage(Helpers::default())
        .manage(StarChart::default())
        .manage(Images::default())
        .manage(mockups::Mockups::default())
        .invoke_handler(tauri::generate_handler![
            kepler_send,
            kepler_answer,
            kepler_reset,
            kepler_chat,
            kepler_history,
            kepler_history_chat,
            kepler_trust,
            helper_job,
            settings_add_folder,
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
            setup_look,
            setup_start,
            app_version,
            update_check,
            update_helpers_working,
            update_install,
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
            models_list,
            models_refresh,
            settings_get,
            settings_set,
            settings_pick_projects_folder,
            images_status,
            images_download,
            images_pause,
            images_remove_model,
            images_list,
            image_make,
            image_stop,
            image_delete,
            image_show,
            image_save_copy,
            image_polish,
            mockups_list,
            mockup_pick,
            mockup_use_favorite,
            mockup_reject,
            mockup_resume,
            mockup_skip,
            window_minimized,
            open_link
        ])
        // Minimized, the window can't be seen: its animations rest.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Resized(_) = event {
                let hidden = window.is_minimized().unwrap_or(false);
                let _ = tauri::Emitter::emit(window, "window-state", serde_json::json!({ "hidden": hidden }));
            }
        })
        .setup(|app| {
            kepler::mark_run();
            kepler::watch_usage(app.handle().clone());
            models::watch(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Arcmin couldn't start");
}
