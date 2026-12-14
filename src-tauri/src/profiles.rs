//! Profiles: the people who use Arcmin on this computer.
//!
//! Each profile has a name, email and phone number, and proves the email with a one-time code
//! the first time it signs in on this computer (and every time, unless "remember me" is on).
//! Codes are sent by Arcmin's account service (Supabase); the service's public key is set at
//! build time from `service.json`. A remembered sign-in is kept in the system's own secure
//! storage (Windows Credential Manager, the macOS Keychain), never in a plain file.
//!
//! Each profile can also have its own Claude sign-in, in its own folder, so switching profiles
//! switches whose Claude plan is used. Claude Code runs its own sign-in page for that, so Arcmin
//! never sees the password.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

const KEYRING_SERVICE: &str = "Arcmin";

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
    /// Has this profile proved its email on this computer?
    #[serde(default)]
    pub verified: bool,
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
    /// Can Arcmin send codes? False until the account service is set up.
    pub codes_ready: bool,
    /// A developer build, which may skip the code while the service isn't set up.
    pub dev: bool,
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

fn supabase() -> Option<(&'static str, &'static str)> {
    let url = option_env!("ARCMIN_SUPABASE_URL")?.trim_end_matches('/');
    let key = option_env!("ARCMIN_SUPABASE_KEY")?;
    (!url.is_empty() && !key.is_empty()).then_some((url, key))
}

/// Call the account service. Its error messages are turned into plain words.
fn service(path: &str, body: Value) -> Result<Value, String> {
    let (url, key) = supabase().ok_or("Sign-in codes aren't set up in this copy of Arcmin yet.")?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
    let mut response = agent
        .post(format!("{url}{path}"))
        .header("apikey", key)
        .send_json(body)
        .map_err(|_| "Couldn't reach Arcmin's sign-in service. Check your internet connection and try again.".to_string())?;
    let status = response.status().as_u16();
    let value: Value = response.body_mut().read_json().unwrap_or(Value::Null);
    if status < 400 {
        return Ok(value);
    }
    let code = value["error_code"].as_str().unwrap_or_default();
    let message = value["msg"]
        .as_str()
        .or(value["error_description"].as_str())
        .or(value["message"].as_str())
        .unwrap_or_default()
        .to_lowercase();
    Err(if status == 429 || code.contains("rate_limit") || message.contains("rate limit") {
        "That's a lot of codes in a row. Wait a minute, then try again.".into()
    } else if code == "otp_expired" || message.contains("expired") || message.contains("invalid") {
        "That code didn't work. Check it, or send a new one.".into()
    } else {
        "Arcmin's sign-in service said no. Try again in a moment.".into()
    })
}

fn keyring_entry(id: &str) -> Option<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, id).ok()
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
        let remembered = self.with(app, |s| s.store.profiles.iter().filter(|p| p.remember && p.verified).cloned().collect())?;
        Ok(AuthState { remembered, current, codes_ready: supabase().is_some(), dev: cfg!(debug_assertions) })
    }

    /// Start signing in: find this person's profile by email, or make a new one.
    pub fn start(&self, app: &AppHandle, first: &str, last: &str, email: &str, phone: &str) -> Result<Profile, String> {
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
                        verified: false,
                        remember: false,
                        claude: ClaudeLink::None,
                    };
                    s.store.profiles.push(p.clone());
                    p
                }
            };
            Self::save(app, s)?;
            Ok(profile)
        })?
    }

    /// Send a one-time code. Email works now; text messages come later.
    pub fn send_code(&self, app: &AppHandle, id: &str, via: &str) -> Result<(), String> {
        let profile = self.get(app, id)?;
        match via {
            "email" => service(
                "/auth/v1/otp",
                json!({
                    "email": profile.email,
                    "create_user": true,
                    "data": { "first_name": profile.first, "last_name": profile.last, "phone": profile.phone },
                }),
            )
            .map(|_| ()),
            _ => Err("Text message codes are coming soon. Use email for now.".into()),
        }
    }

    /// Check a code. On success the profile is signed in, and remembered if asked.
    pub fn verify_code(&self, app: &AppHandle, id: &str, code: &str, remember: bool) -> Result<Profile, String> {
        let profile = self.get(app, id)?;
        let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        if code.len() < 6 {
            return Err("The code is 6 or more numbers. Check your email for it.".into());
        }
        let session = service("/auth/v1/verify", json!({ "type": "email", "email": profile.email, "token": code }))?;
        self.finish_sign_in(app, id, remember, session["refresh_token"].as_str())
    }

    /// Developer builds only, while the account service isn't set up yet.
    pub fn skip_code(&self, app: &AppHandle, id: &str, remember: bool) -> Result<Profile, String> {
        if !cfg!(debug_assertions) || supabase().is_some() {
            return Err("Please use the code from your email.".into());
        }
        self.finish_sign_in(app, id, remember, None)
    }

    fn finish_sign_in(&self, app: &AppHandle, id: &str, remember: bool, refresh: Option<&str>) -> Result<Profile, String> {
        if let Some(entry) = keyring_entry(id) {
            match (remember, refresh) {
                (true, Some(token)) => {
                    let _ = entry.set_password(token);
                }
                (false, _) => {
                    let _ = entry.delete_credential();
                }
                _ => {}
            }
        }
        let profile = self.update(app, id, |p| {
            p.verified = true;
            p.remember = remember;
        })?;
        self.with(app, |s| s.current = Some(id.to_string()))?;
        Ok(profile)
    }

    /// One-click sign-in for a remembered profile. If the service says the saved sign-in has
    /// ended, a new code is needed. Without internet, the remembered sign-in still works.
    pub fn continue_as(&self, app: &AppHandle, id: &str) -> Result<Profile, String> {
        let profile = self.get(app, id)?;
        if !(profile.remember && profile.verified) {
            return Err("Please sign in with a code first.".into());
        }
        if supabase().is_some() {
            let entry = keyring_entry(id).ok_or("Couldn't open this computer's secure storage.")?;
            let saved = entry.get_password().ok();
            let refreshed = match saved {
                Some(token) => service("/auth/v1/token?grant_type=refresh_token", json!({ "refresh_token": token })),
                None => Err("expired".into()),
            };
            match refreshed {
                Ok(session) => {
                    if let Some(token) = session["refresh_token"].as_str() {
                        let _ = entry.set_password(token);
                    }
                }
                Err(e) if e.starts_with("Couldn't reach") => {}
                Err(_) => {
                    let _ = entry.delete_credential();
                    self.update(app, id, |p| p.remember = false)?;
                    return Err("It's been a while, so please sign in with a new code.".into());
                }
            }
        }
        self.with(app, |s| s.current = Some(id.to_string()))?;
        Ok(profile)
    }

    pub fn sign_out(&self, app: &AppHandle) -> Result<(), String> {
        self.with(app, |s| s.current = None)
    }

    /// Take a profile off the welcome screen. Its next sign-in needs a code.
    pub fn forget(&self, app: &AppHandle, id: &str) -> Result<(), String> {
        if let Some(entry) = keyring_entry(id) {
            let _ = entry.delete_credential();
        }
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
