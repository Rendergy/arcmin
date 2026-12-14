//! Projects: what each profile is making, on a board of Planning, Building and Finished.
//!
//! Each project card shows a picture of the project. The user picks one of their open windows
//! (the game, the website, the app) and Arcmin takes a screenshot of it. Arcmin remembers which
//! window it was, so the picture refreshes by itself whenever the board opens and that window is
//! open.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use xcap::image::{imageops::FilterType, DynamicImage, RgbaImage};

use crate::profiles::{self, Profiles};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Game,
    Website,
    App,
    Mix,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Planning,
    Building,
    Finished,
}

/// How much helpers may do without asking first.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    /// Ask before every change and command (Claude Code's "default" mode).
    #[default]
    Ask,
    /// Change files freely, ask before commands ("acceptEdits").
    Edits,
    /// Claude Code decides what is safe and asks only about risky steps ("auto").
    Auto,
}

impl Trust {
    pub fn mode(self) -> &'static str {
        match self {
            Trust::Ask => "default",
            Trust::Edits => "acceptEdits",
            Trust::Auto => "auto",
        }
    }
}

/// Which window a project's picture comes from.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct WindowHint {
    pub app: String,
    pub title: String,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub stage: Stage,
    /// The color of the project's star, 0-359, until it has a picture (and in its solar system).
    pub hue: u16,
    pub created: u64,
    pub updated: u64,
    /// The picture's file, if it has one.
    #[serde(default)]
    pub shot: Option<String>,
    #[serde(default)]
    pub shot_at: Option<u64>,
    #[serde(default)]
    pub window: Option<WindowHint>,
    /// The folder the project's files live in, once chosen.
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub trust: Trust,
    /// The plan Kepler made with the user: a short brief, and the features (future planets).
    #[serde(default)]
    pub brief: Option<String>,
    #[serde(default)]
    pub features: Vec<String>,
}

/// An open window the user can take a picture of.
#[derive(Serialize)]
pub struct OpenWindow {
    pub id: u32,
    pub app: String,
    pub title: String,
    /// A small preview, as a data: URL.
    pub preview: String,
}

#[derive(Default)]
pub struct Projects {
    lock: Mutex<()>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn new_id() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("j{nanos:x}")
}

fn current_id(app: &AppHandle) -> Result<String, String> {
    Ok(app.state::<Profiles>().current(app).ok_or("Please sign in first.")?.id)
}

fn file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(profiles::profile_dir(app, &current_id(app)?)?.join("projects.json"))
}

/// Pictures live where the window is allowed to show them (see tauri.conf.json).
fn shots_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("shots").join(current_id(app)?);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn load(app: &AppHandle) -> Result<Vec<Project>, String> {
    Ok(std::fs::read_to_string(file(app)?).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

fn save(app: &AppHandle, list: &[Project]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    std::fs::write(file(app)?, text).map_err(|e| e.to_string())
}

impl Projects {
    fn edit<R>(&self, app: &AppHandle, f: impl FnOnce(&mut Vec<Project>) -> Result<R, String>) -> Result<R, String> {
        let _guard = self.lock.lock().map_err(|_| "Projects are busy".to_string())?;
        let mut list = load(app)?;
        let out = f(&mut list)?;
        save(app, &list)?;
        Ok(out)
    }

    pub fn list(&self, app: &AppHandle) -> Result<Vec<Project>, String> {
        let _guard = self.lock.lock().map_err(|_| "Projects are busy".to_string())?;
        load(app)
    }

    pub fn create(&self, app: &AppHandle, name: &str, kind: Kind) -> Result<Project, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give your project a name.".into());
        }
        self.edit(app, |list| {
            // Spread star colors around the wheel so neighbors look different.
            let hue = ((list.len() as u32 * 137 + (now() % 360) as u32) % 360) as u16;
            let project = Project {
                id: new_id(),
                name: name.chars().take(60).collect(),
                kind,
                stage: Stage::Planning,
                hue,
                created: now(),
                updated: now(),
                shot: None,
                shot_at: None,
                window: None,
                folder: None,
                trust: crate::settings::get(app).default_trust,
                brief: None,
                features: Vec::new(),
            };
            list.insert(0, project.clone());
            Ok(project)
        })
    }

    pub fn rename(&self, app: &AppHandle, id: &str, name: &str) -> Result<Vec<Project>, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give your project a name.".into());
        }
        self.edit(app, |list| {
            let p = list.iter_mut().find(|p| p.id == id).ok_or("That project is gone.")?;
            p.name = name.chars().take(60).collect();
            p.updated = now();
            Ok(list.clone())
        })
    }

    /// Move a card to a column, just before another card (or to the end of the column).
    pub fn move_to(&self, app: &AppHandle, id: &str, stage: Stage, before: Option<&str>) -> Result<Vec<Project>, String> {
        self.edit(app, |list| {
            let at = list.iter().position(|p| p.id == id).ok_or("That project is gone.")?;
            let mut project = list.remove(at);
            project.stage = stage;
            project.updated = now();
            let index = before
                .and_then(|b| list.iter().position(|p| p.id == b))
                .unwrap_or_else(|| list.iter().rposition(|p| p.stage == stage).map(|i| i + 1).unwrap_or(list.len()));
            list.insert(index, project);
            Ok(list.clone())
        })
    }

    pub fn get(&self, app: &AppHandle, id: &str) -> Result<Project, String> {
        self.list(app)?.into_iter().find(|p| p.id == id).ok_or_else(|| "That project is gone.".to_string())
    }

    pub fn set_folder(&self, app: &AppHandle, id: &str, folder: &std::path::Path) -> Result<Project, String> {
        self.edit(app, |list| {
            let p = list.iter_mut().find(|p| p.id == id).ok_or("That project is gone.")?;
            p.folder = Some(folder.to_string_lossy().into_owned());
            p.updated = now();
            Ok(p.clone())
        })
    }

    pub fn set_plan(&self, app: &AppHandle, id: &str, brief: String, features: Vec<String>) -> Result<Project, String> {
        self.edit(app, |list| {
            let p = list.iter_mut().find(|p| p.id == id).ok_or("That project is gone.")?;
            p.brief = (!brief.trim().is_empty()).then_some(brief);
            p.features = features;
            Ok(p.clone())
        })
    }

    pub fn set_trust(&self, app: &AppHandle, id: &str, trust: Trust) -> Result<Project, String> {
        self.edit(app, |list| {
            let p = list.iter_mut().find(|p| p.id == id).ok_or("That project is gone.")?;
            p.trust = trust;
            Ok(p.clone())
        })
    }

    /// Take a project off the board. Its files on disk are never touched.
    pub fn remove(&self, app: &AppHandle, id: &str) -> Result<Vec<Project>, String> {
        let shots = shots_dir(app)?;
        self.edit(app, |list| {
            list.retain(|p| p.id != id);
            let _ = std::fs::remove_file(shots.join(format!("{id}.jpg")));
            Ok(list.clone())
        })
    }

    /// Take a picture of a window for a project, and remember the window for next time.
    pub fn capture(&self, app: &AppHandle, id: &str, window_id: u32) -> Result<Vec<Project>, String> {
        let window = xcap::Window::all()
            .map_err(|_| "Couldn't look at your open windows.".to_string())?
            .into_iter()
            .find(|w| w.id().ok() == Some(window_id))
            .ok_or("That window closed. Pick another one.")?;
        let hint = WindowHint { app: window.app_name().unwrap_or_default(), title: window.title().unwrap_or_default() };
        let image = window.capture_image().map_err(|_| "Couldn't take a picture of that window.".to_string())?;
        let path = save_shot(&shots_dir(app)?, id, image)?;
        self.edit(app, |list| {
            let p = list.iter_mut().find(|p| p.id == id).ok_or("That project is gone.")?;
            p.shot = Some(path.to_string_lossy().into_owned());
            p.shot_at = Some(now());
            p.window = Some(hint);
            p.updated = now();
            Ok(list.clone())
        })
    }

    /// Refresh the pictures of projects whose window is open right now. Minimized windows are
    /// skipped (they can't be photographed). Returns the list, changed or not.
    pub fn refresh_shots(&self, app: &AppHandle) -> Result<Vec<Project>, String> {
        let list = self.list(app)?;
        let windows = match xcap::Window::all() {
            Ok(w) => w,
            Err(_) => return Ok(list),
        };
        let dir = shots_dir(app)?;
        let mut fresh = Vec::new();
        for project in list.iter().filter(|p| p.stage != Stage::Finished) {
            let Some(hint) = &project.window else { continue };
            let same_app: Vec<_> = windows
                .iter()
                .filter(|w| w.app_name().ok().as_deref() == Some(hint.app.as_str()) && !w.is_minimized().unwrap_or(true))
                .collect();
            // The same title, or the app's only window (titles change, like "Studio - Level 2").
            let found = same_app
                .iter()
                .find(|w| w.title().ok().as_deref() == Some(hint.title.as_str()))
                .or(if same_app.len() == 1 { same_app.first() } else { None });
            if let Some(window) = found {
                if let Ok(image) = window.capture_image() {
                    if let Ok(path) = save_shot(&dir, &project.id, image) {
                        fresh.push((project.id.clone(), path));
                    }
                }
            }
        }
        if fresh.is_empty() {
            return Ok(list);
        }
        self.edit(app, |list| {
            for (id, path) in fresh {
                if let Some(p) = list.iter_mut().find(|p| p.id == id) {
                    p.shot = Some(path.to_string_lossy().into_owned());
                    p.shot_at = Some(now());
                }
            }
            Ok(list.clone())
        })
    }
}

/// Save a picture as a good-quality JPEG, no wider than 1100 pixels.
fn save_shot(dir: &std::path::Path, id: &str, image: RgbaImage) -> Result<PathBuf, String> {
    let mut img = DynamicImage::ImageRgba8(image);
    if img.width() > 1100 {
        img = img.resize(1100, 1100 * img.height() / img.width().max(1), FilterType::Triangle);
    }
    let path = dir.join(format!("{id}.jpg"));
    let rgb = img.to_rgb8();
    let mut out = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let mut encoder = xcap::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 86);
    encoder.encode_image(&rgb).map_err(|_| "Couldn't save the picture.".to_string())?;
    Ok(path)
}

/// The user's open windows that are worth a picture, each with a small preview. Arcmin's own
/// window, tiny windows and system windows are left out.
pub fn open_windows() -> Result<Vec<OpenWindow>, String> {
    const SKIP_APPS: [&str; 6] = ["arcmin", "textinputhost", "shellexperiencehost", "searchhost", "startmenuexperiencehost", "lockapp"];
    const SKIP_TITLES: [&str; 3] = ["Program Manager", "Windows Input Experience", "Arcmin"];
    let own = std::process::id();
    let mut out = Vec::new();
    for window in xcap::Window::all().map_err(|_| "Couldn't look at your open windows.".to_string())? {
        let (Ok(id), Ok(title)) = (window.id(), window.title()) else { continue };
        let app = window.app_name().unwrap_or_default();
        let lower = app.to_lowercase().replace(".exe", "");
        if title.trim().is_empty()
            || window.pid().ok() == Some(own)
            || window.is_minimized().unwrap_or(true)
            || window.width().unwrap_or(0) < 320
            || window.height().unwrap_or(0) < 240
            || SKIP_APPS.iter().any(|s| lower == *s)
            || SKIP_TITLES.contains(&title.as_str())
        {
            continue;
        }
        let Ok(image) = window.capture_image() else { continue };
        let preview = DynamicImage::ImageRgba8(image).thumbnail(420, 280).to_rgb8();
        let mut bytes = Vec::new();
        let mut encoder = xcap::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 75);
        if encoder.encode_image(&preview).is_err() {
            continue;
        }
        let preview = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
        out.push(OpenWindow { id, app, title, preview });
        if out.len() >= 24 {
            break;
        }
    }
    Ok(out)
}

/// A new, empty folder for a project, in Documents/Arcmin Projects, named after it.
/// Where project folders go unless Settings says otherwise: Documents/Arcmin Projects.
pub fn default_projects_folder(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().document_dir().map_err(|_| "Couldn't find your Documents folder.".to_string())?.join("Arcmin Projects"))
}

pub fn new_folder(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    let base = match crate::settings::get(app).projects_folder {
        Some(folder) => PathBuf::from(folder),
        None => default_projects_folder(app)?,
    };
    let clean: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let clean = if clean.is_empty() { "New project".to_string() } else { clean };
    let mut folder = base.join(&clean);
    let mut n = 2;
    while folder.exists() {
        folder = base.join(format!("{clean} {n}"));
        n += 1;
    }
    std::fs::create_dir_all(&folder).map_err(|_| "Couldn't make the project's folder.".to_string())?;
    Ok(folder)
}
