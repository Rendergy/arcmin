//! Profiles: the people who use Arcmin on this computer.
//!
//! Each profile has a name, email and phone number. A remembered profile shows on the welcome
//! screen for one-click sign-in. There's no account check for now: profiles live on this computer.
//!
//! Each profile can also have its own Claude sign-in, in its own folder, so switching profiles
//! switches whose Claude plan is used. Claude Code runs its own sign-in page for that, so Arcmin
//! never sees the password.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

/// Whose Claude this profile uses.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Default, Debug)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeLink {
    /// Not chosen yet.
    #[default]
    None,
    /// The Claude account already signed in on this computer.
    Shared,
    /// Its own Claude sign-in, kept in the profile's folder.
    Own,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Profile {
    pub id: String,
    pub first: String,
    pub last: String,
    pub email: String,
    pub phone: String,
    pub created: u64,
    /// Show this profile on the welcome screen for one-click sign-in.
    #[serde(default)]
    pub remember: bool,
    #[serde(default)]
    pub claude: ClaudeLink,
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    profiles: Vec<Profile>,
}

#[derive(Default)]
pub struct Profiles {
    inner: Mutex<State>,
}

#[derive(Default)]
struct State {
    store: Store,
    loaded: bool,
    current: Option<String>,
}

/// What the welcome screen needs to know.
#[derive(Serialize)]
pub struct AuthState {
    /// Remembered profiles, for one-click sign-in.
    pub remembered: Vec<Profile>,
    pub current: Option<Profile>,
}

#[derive(Serialize)]
pub struct ClaudeStatus {
    pub installed: bool,
    pub signed_in: bool,
    pub email: Option<String>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn new_id() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("p{:x}{:04x}", nanos, std::process::id() & 0xffff)
}

fn store_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("profiles.json"))
}

/// A profile's own folder, for its usage, Kepler's notes and (if it has one) its Claude sign-in.
pub fn profile_dir(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("profiles").join(id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn clean_phone(phone: &str) -> Option<String> {
    let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
    match digits.len() {
        10 => Some(format!("+1{digits}")),
        11..=15 => Some(format!("+{digits}")),
        _ => None,
    }
}

fn valid_email(email: &str) -> bool {
    let Some((name, domain)) = email.split_once('@') else { return false };
    !name.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') && !email.contains(' ')
}

impl Profiles {
    fn with<R>(&self, app: &AppHandle, f: impl FnOnce(&mut State) -> R) -> Result<R, String> {
        let mut state = self.inner.lock().map_err(|_| "Profiles are busy".to_string())?;
        if !state.loaded {
            state.store = store_file(app)
                .ok()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            state.loaded = true;
        }
        Ok(f(&mut state))
    }

    fn save(app: &AppHandle, state: &State) -> Result<(), String> {
        let path = store_file(app)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(&state.store).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn get(&self, app: &AppHandle, id: &str) -> Result<Profile, String> {
        self.with(app, |s| s.store.profiles.iter().find(|p| p.id == id).cloned())?
            .ok_or_else(|| "That profile isn't on this computer anymore.".to_string())
    }

    fn update(&self, app: &AppHandle, id: &str, f: impl FnOnce(&mut Profile)) -> Result<Profile, String> {
        self.with(app, |s| {
            let profile = s.store.profiles.iter_mut().find(|p| p.id == id).ok_or("That profile isn't on this computer anymore.")?;
            f(profile);
            let out = profile.clone();
            Self::save(app, s)?;
            Ok(out)
        })?
    }

    pub fn current(&self, app: &AppHandle) -> Option<Profile> {
        self.with(app, |s| {
            let id = s.current.clone()?;
            s.store.profiles.iter().find(|p| p.id == id).cloned()
        })
        .ok()
        .flatten()
    }

    pub fn state(&self, app: &AppHandle) -> Result<AuthState, String> {
        let current = self.current(app);
        let remembered = self.with(app, |s| s.store.profiles.iter().filter(|p| p.remember).cloned().collect())?;
        Ok(AuthState { remembered, current })
    }

    /// Sign in: find this person's profile by email, or make a new one.
    pub fn start(&self, app: &AppHandle, first: &str, last: &str, email: &str, phone: &str, remember: bool) -> Result<Profile, String> {
        let (first, last, email) = (first.trim(), last.trim(), email.trim().to_lowercase());
        if first.is_empty() || last.is_empty() {
            return Err("Please add your first and last name.".into());
        }
        if !valid_email(&email) {
            return Err("That email doesn't look right. Check it and try again.".into());
        }
        let phone = clean_phone(phone).ok_or("That phone number doesn't look right. Include the area code.")?;
        self.with(app, |s| {
            let profile = match s.store.profiles.iter_mut().find(|p| p.email == email) {
                Some(p) => {
                    p.first = first.to_string();
                    p.last = last.to_string();
                    p.phone = phone.clone();
                    p.remember = remember;
                    p.clone()
                }
                None => {
                    let p = Profile {
                        id: new_id(),
                        first: first.to_string(),
                        last: last.to_string(),
                        email: email.clone(),
                        phone: phone.clone(),
                        created: now(),
                        remember,
                        claude: ClaudeLink::None,
                    };
                    s.store.profiles.push(p.clone());
                    p
                }
            };
            Self::save(app, s)?;
            s.current = Some(profile.id.clone());
            Ok(profile)
        })?
    }

    /// One-click sign-in for a remembered profile.
    pub fn continue_as(&self, app: &AppHandle, id: &str) -> Result<Profile, String> {
        let profile = self.get(app, id)?;
        if !profile.remember {
            return Err("Please sign in with your details.".into());
        }
        self.with(app, |s| s.current = Some(id.to_string()))?;
        Ok(profile)
    }

    pub fn sign_out(&self, app: &AppHandle) -> Result<(), String> {
        self.with(app, |s| s.current = None)
    }

    /// Take a profile off the welcome screen.
    pub fn forget(&self, app: &AppHandle, id: &str) -> Result<(), String> {
        self.update(app, id, |p| p.remember = false).map(|_| ())
    }

    pub fn set_claude(&self, app: &AppHandle, link: ClaudeLink) -> Result<Profile, String> {
        let id = self.current(app).ok_or("Please sign in first.")?.id;
        self.update(app, &id, |p| p.claude = link)
    }
}

/// The folder Claude Code keeps its sign-in in for this profile, or None to use the computer's
/// usual Claude sign-in.
pub fn claude_dir(app: &AppHandle, profile: &Profile) -> Option<PathBuf> {
    (profile.claude == ClaudeLink::Own).then(|| profile_dir(app, &profile.id).ok().map(|d| d.join("claude"))).flatten()
}


/// Is Claude Code installed, and who is signed in? `own` checks the profile's own folder instead
/// of the computer's usual sign-in.
pub fn claude_status(app: &AppHandle, own: bool) -> ClaudeStatus {
    let mut cmd = Command::new(crate::kepler::claude_program());
    cmd.args(["auth", "status", "--json"]).stdin(Stdio::null()).stderr(Stdio::null());
    if own {
        if let Some(dir) = app.state::<Profiles>().current(app).and_then(|p| profile_dir(app, &p.id).ok()) {
            cmd.env("CLAUDE_CONFIG_DIR", dir.join("claude"));
        }
    }
    no_window(&mut cmd);
    match cmd.output() {
        Ok(out) => {
            let value: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
            ClaudeStatus {
                installed: true,
                signed_in: value["loggedIn"].as_bool().unwrap_or(false),
                email: value["email"].as_str().map(str::to_string),
            }
        }
        Err(_) => ClaudeStatus { installed: false, signed_in: false, email: None },
    }
}

/// Open Claude's own sign-in page in the browser for this profile's own Claude folder. When it
/// finishes, the `claude_login` event says whether it worked.
pub fn claude_sign_in(app: &AppHandle) -> Result<(), String> {
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let dir = profile_dir(app, &profile.id)?.join("claude");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(crate::kepler::claude_program());
    cmd.args(["auth", "login", "--claudeai", "--email", &profile.email])
        .env("CLAUDE_CONFIG_DIR", &dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|_| "Couldn't start Claude Code. Is it installed?".to_string())?;
    let app = app.clone();
    std::thread::spawn(move || {
        let ok = child.wait().map(|s| s.success()).unwrap_or(false);
        let signed_in = ok && claude_status(&app, true).signed_in;
        if signed_in {
            let _ = app.state::<Profiles>().set_claude(&app, ClaudeLink::Own);
        }
        let _ = app.emit("claude_login", signed_in);
    });
    Ok(())
}

pub fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}
