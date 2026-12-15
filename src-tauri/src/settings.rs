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
    /// Claude model for helpers: "default" (Claude Code's own choice), "opus", "sonnet", "haiku" or "fable".
    pub helper_model: String,
    /// How hard helpers think: "default", "low", "medium", "high", "xhigh" or "max".
    pub helper_effort: String,
    pub kepler_model: String,
    pub kepler_effort: String,
    /// How much a new project's helpers may do without asking.
    pub default_trust: Trust,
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
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            helper_model: "default".into(),
            helper_effort: "default".into(),
            kepler_model: "default".into(),
            kepler_effort: "default".into(),
            default_trust: Trust::Ask,
            suggestions: true,
            own_connectors: true,
            motion: "full".into(),
            projects_folder: None,
            compact_at: "400k".into(),
        }
    }
}

const MODELS: [&str; 5] = ["default", "opus", "sonnet", "haiku", "fable"];
const EFFORTS: [&str; 6] = ["default", "low", "medium", "high", "xhigh", "max"];
const COMPACT: [(&str, &str); 5] = [("200k", "200000"), ("400k", "400000"), ("600k", "600000"), ("800k", "800000"), ("auto", "")];

impl Settings {
    fn clean(mut self) -> Self {
        for (value, allowed) in [
            (&mut self.helper_model, &MODELS[..]),
            (&mut self.kepler_model, &MODELS[..]),
            (&mut self.helper_effort, &EFFORTS[..]),
            (&mut self.kepler_effort, &EFFORTS[..]),
        ] {
            if !allowed.contains(&value.as_str()) {
                *value = "default".into();
            }
        }
        if !COMPACT.iter().any(|(k, _)| *k == self.compact_at) {
            self.compact_at = "400k".into();
        }
        if self.motion != "less" {
            self.motion = "full".into();
        }
        self.projects_folder = self.projects_folder.filter(|f| !f.trim().is_empty());
        self
    }

    /// Claude Code options for a helper (`kepler` false) or for Kepler.
    pub fn claude_args(&self, cmd: &mut Command, kepler: bool) {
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
