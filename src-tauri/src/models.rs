//! The Claude models people can pick in Settings.
//!
//! Nothing here is a fixed list: Arcmin asks Claude Code which models the signed-in account can
//! use, and keeps Claude Code itself up to date, so a new Claude shows up without a new Arcmin.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::kepler::claude_program;
use crate::profiles::{self, Profiles};

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Model {
    /// What Claude Code is told: "default", a family name that follows its newest version
    /// ("opus"), or one exact version ("claude-opus-5-5").
    pub value: String,
    pub name: String,
    pub about: String,
    /// Follows the newest version on its own.
    pub follows: bool,
    /// An earlier version, kept under "Older versions".
    pub older: bool,
}

fn model(value: &str, name: &str, about: &str) -> Model {
    Model { value: value.into(), name: name.into(), about: about.into(), follows: true, older: false }
}

/// What to show before Claude Code has answered once.
fn built_in() -> Vec<Model> {
    vec![
        model("default", "Claude's pick", "Whatever Claude Code would use on its own"),
        model("opus", "Opus", "The newest Opus. The best all-rounder"),
        model("sonnet", "Sonnet", "The newest Sonnet. Quick and capable, and lighter on your limits"),
        model("haiku", "Haiku", "The newest Haiku. The fastest and lightest, for simple jobs"),
        model("fable", "Fable", "The newest Fable. The most capable Claude, but it uses your limits fastest"),
    ]
}

/// Whether a saved model choice is safe to hand to Claude Code as an option.
pub fn looks_valid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '[' | ']'))
}

/// Claude Code's own list, in plain words.
fn read_models(list: &Value) -> Vec<Model> {
    let entries: Vec<&Value> = list.as_array().into_iter().flatten().collect();
    let text = |m: &Value, key: &str| m[key].as_str().unwrap_or("").trim().to_string();
    let mut out = Vec::new();
    for m in &entries {
        let value = text(m, "value");
        if !looks_valid(&value) || out.iter().any(|o: &Model| o.value == value) {
            continue;
        }
        let resolved = text(m, "resolvedModel");
        let shown = text(m, "displayName");
        let about = text(m, "description");
        if value == "default" {
            // Name the model Claude's pick lands on today, from the entry that shares it.
            let today = entries
                .iter()
                .find(|o| o["value"] != "default" && !resolved.is_empty() && o["resolvedModel"].as_str() == Some(resolved.as_str()))
                .map(|o| text(o, "displayName"))
                .filter(|n| !n.is_empty());
            let about = match today {
                Some(name) => format!("Right now that's {name}. It moves to the newest Claude on its own"),
                None => "Whatever Claude Code would use on its own".to_string(),
            };
            out.push(Model { value, name: "Claude's pick".into(), about, follows: true, older: false });
            continue;
        }
        if shown.is_empty() {
            continue;
        }
        // A family name ("opus") follows its newest version; a full id stays on one version.
        let follows = !value.starts_with("claude-");
        let family = shown.split_whitespace().next().unwrap_or("Claude").to_string();
        let about = match (follows, about.is_empty()) {
            (true, false) => format!("{about}. Moves to the next {family} on its own when one comes out"),
            (true, true) => format!("Moves to the next {family} on its own when one comes out"),
            (false, false) => format!("{about}. Stays on this exact version"),
            (false, true) => "Stays on this exact version".to_string(),
        };
        out.push(Model { value, name: shown, about, follows, older: m["overflow"] == true });
    }
    out
}

/// Ask Claude Code which models this account can use. This sends no prompt, so it costs nothing.
fn fetch(app: &AppHandle) -> Option<Vec<Model>> {
    let profile = app.state::<Profiles>().current(app)?;
    let mut cmd = Command::new(claude_program());
    if let Some(dir) = profiles::claude_dir(app, &profile) {
        cmd.env("CLAUDE_CONFIG_DIR", dir);
    }
    // No add-ons: only the list is wanted, and it comes back sooner without them.
    cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--strict-mcp-config"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    profiles::no_window(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let ask = json!({ "type": "control_request", "request_id": "models", "request": { "subtype": "initialize" } });
    let _ = writeln!(stdin, "{ask}");
    let _ = stdin.flush();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if v["type"] == "control_response" && v["response"]["request_id"] == "models" {
                    let _ = tx.send(v);
                    return;
                }
            }
        }
    });
    let reply = rx.recv_timeout(Duration::from_secs(25)).ok();
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    let models = read_models(&reply?["response"]["response"]["models"]);
    // A real answer always has Claude's pick and at least one model to choose.
    (models.len() > 1 && models.iter().any(|m| m.value == "default")).then_some(models)
}

/// The list belongs to a Claude account, like the usage bars.
fn file(app: &AppHandle) -> Option<PathBuf> {
    let profile = app.state::<Profiles>().current(app)?;
    let dir = match profiles::claude_dir(app, &profile) {
        Some(_) => profiles::profile_dir(app, &profile.id).ok()?,
        None => app.path().app_data_dir().ok()?,
    };
    Some(dir.join("models.json"))
}

/// The last list Claude Code gave (or the built-in one, before the first answer).
pub fn list(app: &AppHandle) -> Vec<Model> {
    file(app)
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str::<Vec<Model>>(&t).ok())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(built_in)
}

/// A saved choice that Claude no longer offers moves to the newest of its family
/// ("claude-opus-4-6" to "opus"), or to Claude's pick.
fn still_offered(choice: &str, models: &[Model]) -> String {
    if models.iter().any(|m| m.value == choice) {
        return choice.to_string();
    }
    models
        .iter()
        .find(|m| m.follows && m.value != "default" && choice.contains(&format!("-{}-", m.value)))
        .map(|m| m.value.clone())
        .unwrap_or_else(|| "default".into())
}

/// Ask Claude Code for the list now, keep it, and tell the page.
pub fn refresh(app: &AppHandle) -> Vec<Model> {
    let Some(models) = fetch(app) else { return list(app) };
    if let Some(f) = file(app) {
        if let Ok(text) = serde_json::to_string_pretty(&models) {
            let _ = std::fs::write(f, text);
        }
    }
    let mut settings = crate::settings::get(app);
    let (helper, kepler) = (still_offered(&settings.helper_model, &models), still_offered(&settings.kepler_model, &models));
    if (helper.as_str(), kepler.as_str()) != (settings.helper_model.as_str(), settings.kepler_model.as_str()) {
        settings.helper_model = helper;
        settings.kepler_model = kepler;
        let _ = crate::settings::set(app, settings);
    }
    let _ = app.emit("models", &models);
    models
}

/// Bring Claude Code itself up to date (its own updater; it does nothing when already current).
/// Chats that are running keep going on the version they started with.
fn update_claude() {
    let mut cmd = Command::new(claude_program());
    cmd.arg("update").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    profiles::no_window(&mut cmd);
    let Ok(mut child) = cmd.spawn() else { return };
    let since = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(None) if since.elapsed() < Duration::from_secs(600) => std::thread::sleep(Duration::from_millis(500)),
            Ok(Some(_)) => return,
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

/// Stay current: when Arcmin opens and every six hours after, update Claude Code and then ask
/// it for its models, so the newest Claude appears in Settings by itself.
pub fn watch(app: AppHandle) {
    std::thread::spawn(move || loop {
        // Wait for someone to sign in: the list belongs to their Claude account.
        while app.state::<Profiles>().current(&app).is_none() {
            std::thread::sleep(Duration::from_secs(5));
        }
        update_claude();
        refresh(&app);
        std::thread::sleep(Duration::from_secs(6 * 60 * 60));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude_says() -> Value {
        json!([
            { "value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)", "description": "Opus 5.6 · For complex work and everyday tasks" },
            { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6", "description": "For complex work and everyday tasks" },
            { "value": "claude-opus-5-5", "resolvedModel": "claude-opus-5-5", "displayName": "Opus 5.5", "description": "For complex work and everyday tasks" },
            { "value": "claude-opus-4-8", "resolvedModel": "claude-opus-4-8", "displayName": "Opus 4.8", "description": "", "overflow": true },
            { "value": "--dangerous", "displayName": "Nope" },
        ])
    }

    #[test]
    fn reads_claudes_own_list() {
        let models = read_models(&claude_says());
        assert_eq!(models.iter().map(|m| m.value.as_str()).collect::<Vec<_>>(), ["default", "opus", "claude-opus-5-5", "claude-opus-4-8"]);
        assert_eq!(models[0].name, "Claude's pick");
        assert!(models[0].about.contains("Opus 5.6"));
        assert_eq!((models[1].name.as_str(), models[1].follows, models[1].older), ("Opus 5.6", true, false));
        assert!(models[1].about.contains("next Opus"));
        assert_eq!((models[2].follows, models[2].older), (false, false));
        assert_eq!((models[3].older, models[3].about.as_str()), (true, "Stays on this exact version"));
    }

    #[test]
    fn a_dropped_version_moves_to_its_family() {
        let models = read_models(&claude_says());
        assert_eq!(still_offered("claude-opus-5-5", &models), "claude-opus-5-5");
        assert_eq!(still_offered("claude-opus-4-6", &models), "opus");
        assert_eq!(still_offered("claude-sonnet-4-6", &models), "default");
        assert_eq!(still_offered("opus", &models), "opus");
    }

    #[test]
    fn only_plain_model_names_reach_claude_code() {
        assert!(looks_valid("claude-haiku-4-5-20251001"));
        assert!(looks_valid("opus[1m]"));
        assert!(!looks_valid("--settings"));
        assert!(!looks_valid("opus; rm"));
        assert!(!looks_valid(""));
    }
}
