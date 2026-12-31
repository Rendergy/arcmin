//! Settings: each profile's own choices, kept in its folder as settings.json.
//!
//! These replace Claude Code's slash commands for the things people actually change: which Claude
//! model and how much effort, how much helpers may do on their own, where projects go, and how
//! much the app moves.

use std::path::PathBuf;
use std::process::Command;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::profiles::{self, Profiles};
use crate::projects::Trust;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Claude model for helpers: "default" (Claude Code's own choice), a family that follows its newest
    /// version ("opus"), or one exact version ("claude-opus-5-5"). The choices come from `models`.
    pub helper_model: String,
    /// How hard helpers think: "default", "low", "medium", "high", "xhigh" or "max".
    pub helper_effort: String,
    pub kepler_model: String,
    pub kepler_effort: String,
    /// How much a new project's helpers may do without asking.
    pub default_trust: Trust,
    /// How much Kepler may do without asking.
    pub kepler_trust: Trust,
    /// Whether new projects start with idea rockets turned on.
    pub suggestions: bool,
    /// Let Kepler and helpers use the add-ons (MCP connectors) set up in the user's own Claude.
    pub own_connectors: bool,
    /// "full" or "less".
    pub motion: String,
    /// Where new project folders go. None means Documents/Arcmin Projects.
    pub projects_folder: Option<String>,
    /// How long a chat gets before Claude condenses its history: "200k", "400k", "600k",
    /// "800k" tokens, or "auto" for Claude Code's own choice.
    pub compact_at: String,
    /// After finishing a planet, a helper with a long chat starts a new one from their own notes.
    pub fresh_planets: bool,
    /// How helpers talk while they work: Claude Code's output style ("default", "Explanatory" or "Learning").
    pub output_style: String,
    /// Fast mode: quicker answers on the models that have it, using the user's limits faster.
    pub fast: bool,
    /// Notes Kepler and every helper read, like Claude's memory file.
    pub notes: String,
    /// More folders Kepler and helpers may use, besides each project's own.
    pub extra_folders: Vec<String>,
    /// How many past Kepler chats to keep (one for each time Arcmin was opened). 0 keeps none.
    pub chat_history: u32,
    /// Memory savers. Show a project as a plain list instead of drawing its solar system.
    pub hide_system: bool,
    /// A still background instead of the moving sky.
    pub still_sky: bool,
    /// Let go of the picture engine soon after each picture, instead of keeping it loaded for minutes.
    pub quick_unload: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            // The newest Opus, whichever version that is.
            helper_model: "opus".into(),
            helper_effort: "default".into(),
            kepler_model: "opus".into(),
            kepler_effort: "default".into(),
            default_trust: Trust::Auto,
            kepler_trust: Trust::Auto,
            suggestions: true,
            own_connectors: true,
            motion: "full".into(),
            projects_folder: None,
            compact_at: "200k".into(),
            fresh_planets: true,
            output_style: "default".into(),
            fast: false,
            notes: String::new(),
            extra_folders: Vec::new(),
            chat_history: 10,
            hide_system: false,
            still_sky: false,
            quick_unload: false,
        }
    }
}

const EFFORTS: [&str; 6] = ["default", "low", "medium", "high", "xhigh", "max"];
const STYLES: [&str; 3] = ["default", "Explanatory", "Learning"];
const COMPACT: [(&str, &str); 5] = [("200k", "200000"), ("400k", "400000"), ("600k", "600000"), ("800k", "800000"), ("auto", "")];

impl Settings {
    fn clean(mut self) -> Self {
        for value in [&mut self.helper_model, &mut self.kepler_model] {
            if !crate::models::looks_valid(value) {
                *value = "default".into();
            }
        }
        for value in [&mut self.helper_effort, &mut self.kepler_effort] {
            if !EFFORTS.contains(&value.as_str()) {
                *value = "default".into();
            }
        }
        if !COMPACT.iter().any(|(k, _)| *k == self.compact_at) {
            self.compact_at = "200k".into();
        }
        if self.motion != "less" {
            self.motion = "full".into();
        }
        self.projects_folder = self.projects_folder.filter(|f| !f.trim().is_empty());
        if !STYLES.contains(&self.output_style.as_str()) {
            self.output_style = "default".into();
        }
        self.notes = self.notes.trim().chars().take(4000).collect();
        let mut folders: Vec<String> = Vec::new();
        for f in self.extra_folders.iter().map(|f| f.trim()).filter(|f| !f.is_empty()) {
            if !folders.iter().any(|g| g.eq_ignore_ascii_case(f)) && folders.len() < 20 {
                folders.push(f.to_string());
            }
        }
        self.extra_folders = folders;
        self.chat_history = self.chat_history.min(100);
        self
    }

    /// A short tag that changes whenever the notes do (empty for no notes).
    pub fn notes_tag(&self) -> String {
        use sha2::{Digest, Sha256};
        if self.notes.is_empty() {
            return String::new();
        }
        Sha256::digest(self.notes.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
    }

    /// For a conversation that started before the notes changed: the new notes, to send with the next
    /// message. (A picked-up conversation keeps going on what it was told before.)
    pub fn notes_update(&self, seen: &str) -> Option<String> {
        if self.notes_tag() == seen {
            return None;
        }
        Some(if self.notes.is_empty() {
            "(Arcmin: the user cleared their notes in Settings, so the earlier notes no longer apply.)".to_string()
        } else {
            format!("(Arcmin: the user changed their notes in Settings. From now on, follow these:\n{})", self.notes)
        })
    }

    /// The user's notes, ready to add to Kepler's or a helper's instructions.
    pub fn notes_prompt(&self) -> String {
        if self.notes.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nThe user's notes (they keep these in Arcmin's Settings, and \"my notes\" means these). Follow them in everything \
                 you do:\n{}",
                self.notes
            )
        }
    }

    /// Claude Code options for a helper (`kepler` false) or for Kepler.
    /// `memory`: the memory folder to use instead of the working folder's own.
    pub fn claude_args(&self, cmd: &mut Command, kepler: bool, memory: Option<&std::path::Path>) {
        let (model, effort) = if kepler { (&self.kepler_model, &self.kepler_effort) } else { (&self.helper_model, &self.helper_effort) };
        if model != "default" {
            cmd.args(["--model", model]);
        }
        if effort != "default" {
            cmd.args(["--effort", effort]);
        }
        if !self.own_connectors {
            cmd.arg("--strict-mcp-config");
        }
        // Output style and fast mode are Claude Code settings: they go in as one small settings blob.
        let mut extra = serde_json::Map::new();
        if !kepler && self.output_style != "default" {
            extra.insert("outputStyle".into(), self.output_style.clone().into());
        }
        if self.fast {
            extra.insert("fastMode".into(), true.into());
        }
        if let Some(memory) = memory {
            extra.insert("autoMemoryDirectory".into(), memory.to_string_lossy().into_owned().into());
        }
        if !extra.is_empty() {
            cmd.args(["--settings", &serde_json::Value::Object(extra).to_string()]);
        }
        for folder in self.extra_folders.iter().filter(|f| std::path::Path::new(f).is_dir()) {
            cmd.args(["--add-dir", folder]);
        }
        // Condense the chat's history once it reaches this many tokens.
        if let Some((_, tokens)) = COMPACT.iter().find(|(k, _)| *k == self.compact_at).filter(|(_, t)| !t.is_empty()) {
            cmd.env("CLAUDE_CODE_AUTO_COMPACT_WINDOW", tokens);
        }
    }
}

fn file(app: &AppHandle) -> Option<PathBuf> {
    let profile = app.state::<Profiles>().current(app)?;
    profiles::profile_dir(app, &profile.id).ok().map(|d| d.join("settings.json"))
}

/// The signed-in profile's settings (the defaults if nobody is signed in or nothing is saved).
pub fn get(app: &AppHandle) -> Settings {
    file(app)
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
        .unwrap_or_default()
        .clean()
}

pub fn set(app: &AppHandle, settings: Settings) -> Result<Settings, String> {
    let settings = settings.clean();
    let f = file(app).ok_or("Please sign in first.")?;
    std::fs::write(f, serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(settings)
}
