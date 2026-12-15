//! First-time setup: Arcmin gets the two programs its helpers need, so people don't have to.
//!
//! - **Claude Code** runs the helpers. It comes from Anthropic's own installer, unchanged, and signing
//!   in stays on Claude's own page (see `profiles::claude_sign_in`).
//! - **Git** gives each helper their own copy of a project (see `copies`). Arcmin works without it,
//!   so a problem with Git never stops someone from carrying on.
//!
//! Both install for this user only, so no admin password is needed. What the installers say goes to
//! `setup-claude.log` and `setup-git.log` in Arcmin's data folder.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::{copies, kepler, profiles};

/// Longest to wait for one installer.
const PATIENCE: Duration = Duration::from_secs(20 * 60);

#[derive(Clone, Copy, Serialize, PartialEq, Default, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    #[default]
    Missing,
    Working,
    Done,
    Failed,
}

#[derive(Clone, Copy, Serialize, Default, Debug)]
pub struct SetupState {
    pub claude: Part,
    pub git: Part,
    /// On a Mac, Apple's own window asks before it installs Git.
    pub apple_asks: bool,
}

#[derive(Default)]
pub struct Setup {
    state: Mutex<SetupState>,
}

impl Setup {
    /// What's on this computer now. Anything being installed, or that just failed, keeps saying so.
    pub fn look(&self) -> SetupState {
        let (claude, git) = (claude_works(), copies::available());
        let mut state = self.state.lock().unwrap();
        state.claude = seen(state.claude, claude);
        state.git = seen(state.git, git);
        *state
    }

    /// Mark what's missing as being installed, and say which parts that is.
    fn claim(&self) -> (bool, bool) {
        self.look();
        let mut state = self.state.lock().unwrap();
        let take = |part: &mut Part| {
            let wanted = matches!(part, Part::Missing | Part::Failed);
            if wanted {
                *part = Part::Working;
            }
            wanted
        };
        (take(&mut state.claude), take(&mut state.git))
    }
}

fn seen(now: Part, works: bool) -> Part {
    match now {
        Part::Working => Part::Working,
        _ if works => Part::Done,
        Part::Failed => Part::Failed,
        _ => Part::Missing,
    }
}

fn change(app: &AppHandle, f: impl FnOnce(&mut SetupState)) {
    let setup = app.state::<Setup>();
    let mut state = setup.state.lock().unwrap();
    f(&mut state);
    let _ = app.emit("setup", *state);
}

fn result(ok: bool) -> Part {
    if ok { Part::Done } else { Part::Failed }
}

/// Install whatever is missing, in the background. The `setup` event reports each change.
pub fn start(app: &AppHandle) {
    let (claude, git) = app.state::<Setup>().claim();
    change(app, |_| {});
    if claude {
        let app = app.clone();
        std::thread::spawn(move || {
            run(&app, &mut claude_installer(), "setup-claude.log");
            let ok = claude_works();
            change(&app, |s| s.claude = result(ok));
        });
    }
    if git {
        let app = app.clone();
        std::thread::spawn(move || {
            let started = run(&app, &mut git_installer(), "setup-git.log");
            // Apple's command only opens a window; the install itself carries on there.
            if cfg!(target_os = "macos") && started {
                change(&app, |s| s.apple_asks = true);
                let since = Instant::now();
                while !copies::available() && since.elapsed() < PATIENCE {
                    std::thread::sleep(Duration::from_secs(4));
                }
            }
            let ok = copies::available();
            change(&app, |s| {
                s.git = result(ok);
                s.apple_asks = false;
            });
        });
    }
}

/// Anthropic's own installer for Claude Code (code.claude.com/docs/en/setup).
fn claude_installer() -> Command {
    if cfg!(windows) {
        let mut cmd = Command::new("powershell.exe");
        // Opened from a newer PowerShell, Arcmin inherits its module folders, which break this one.
        cmd.env_remove("PSModulePath");
        cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command"]).arg(
            "[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072; \
             irm https://claude.ai/install.ps1 | iex",
        );
        cmd
    } else {
        let mut cmd = Command::new("/bin/bash");
        cmd.args(["-c", "set -o pipefail; curl -fsSL https://claude.ai/install.sh | bash"]);
        cmd
    }
}

fn git_installer() -> Command {
    if cfg!(windows) {
        let mut cmd = Command::new("winget");
        cmd.args(["install", "--id", "Git.Git", "-e", "--source", "winget", "--scope", "user", "--silent"]);
        cmd.args(["--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"]);
        cmd
    } else {
        let mut cmd = Command::new("/usr/bin/xcode-select");
        cmd.arg("--install");
        cmd
    }
}

/// Run an installer with its words going to a log file. True when it says it worked.
fn run(app: &AppHandle, cmd: &mut Command, log: &str) -> bool {
    let file = app.path().app_data_dir().ok().and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        File::create(dir.join(log)).ok()
    });
    let copy = file.as_ref().and_then(|f| f.try_clone().ok());
    cmd.stdin(Stdio::null());
    cmd.stdout(file.map_or_else(Stdio::null, Stdio::from));
    cmd.stderr(copy.map_or_else(Stdio::null, Stdio::from));
    profiles::no_window(cmd);
    let Ok(mut child) = cmd.spawn() else { return false };
    let since = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if since.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(400)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn claude_works() -> bool {
    let mut cmd = Command::new(kepler::claude_program());
    cmd.arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    profiles::no_window(&mut cmd);
    cmd.status().is_ok_and(|s| s.success())
}

/// Let Arcmin and everything it starts find programs in their usual places. A program installed
/// while Arcmin runs isn't on its PATH yet, and apps opened from a Mac's Dock get a very short one.
/// Call it first thing, before any threads start.
pub fn widen_path() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&current).collect();
    for dir in usual_places() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        std::env::set_var("PATH", path);
    }
}

fn usual_places() -> Vec<PathBuf> {
    let under = |var: &str, rest: &str| std::env::var_os(var).map(|base| Path::new(&base).join(rest));
    if cfg!(windows) {
        [
            under("USERPROFILE", r".local\bin"),
            under("LOCALAPPDATA", r"Programs\Git\cmd"),
            under("ProgramFiles", r"Git\cmd"),
            under("LOCALAPPDATA", r"Microsoft\WindowsApps"),
        ]
        .into_iter()
        .flatten()
        .collect()
    } else {
        let mut places: Vec<PathBuf> = under("HOME", ".local/bin").into_iter().collect();
        places.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        places
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Really installs both programs, so only the throwaway computers on GitHub run these.
    #[test]
    #[ignore]
    fn really_installs_claude() {
        widen_path();
        assert!(!claude_works(), "Claude Code is already here, so this proves nothing");
        assert!(claude_installer().status().unwrap().success());
        assert!(claude_works());
    }

    #[test]
    #[ignore]
    fn really_installs_git() {
        widen_path();
        assert!(!copies::available(), "Git is already here, so this proves nothing");
        assert!(git_installer().status().unwrap().success());
        assert!(copies::available());
    }

    #[test]
    fn working_stays_until_the_installer_ends() {
        assert_eq!(seen(Part::Working, true), Part::Working);
        assert_eq!(seen(Part::Failed, true), Part::Done);
        assert_eq!(seen(Part::Failed, false), Part::Failed);
        assert_eq!(seen(Part::Done, false), Part::Missing);
    }
}
