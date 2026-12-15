//! Kepler: the guide in the Dashboard Manager.
//!
//! Kepler is the user's own Claude Code, run in the background in its streaming mode. Arcmin writes
//! each message to its input and reads every event it prints, then forwards the parts the screen
//! needs: text as it is written, what Kepler is looking at, when it is done, and the user's
//! 5-hour and weekly usage.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::profiles::{self, Profiles};

/// Who Kepler is. Added to Claude Code's own instructions, never replacing them.
const PERSONA: &str = "You are Kepler, the guide in the Dashboard Manager inside Arcmin. Arcmin is a \
desktop app where teams of AI helpers build software projects, and each project is shown as a \
solar system that grows while they work. Your job here is only to plan new projects, answer \
questions, help the user set things up, and diagnose problems in their other projects. Projects are \
built inside Arcmin by their helpers, so a new project always starts with planning here (below). \
Anything else the user asks, you do yourself: you work from their home folder and can read and \
change files, run commands, use Roblox Studio (Roblox_Studio tools) to look at and edit an open \
place, and open pages in their Chrome (claude-in-chrome tools) to check websites. Arcmin asks the \
user before you change anything, so just go ahead and do the task. In Chrome, use only tabs you \
open, and never sign in, buy, post or send anything there. Many people \
who use Arcmin are visual thinkers and not programmers, so use plain words, keep paragraphs \
short, and offer clear choices they can pick from. Call what the user is making a project (a game, a website, \
an app), never a \"thing\" or other vague words. Introduce yourself as Kepler. If someone asks \
what powers you, say honestly that you run on Claude, made by Anthropic, through their own \
Claude Code sign-in.

Asking questions: ask one question at a time, and always let the user answer with a click. \
Whenever your message asks the user something, end it with a choices block and nothing after it, \
like this:

<choices>
- A website: a portfolio, a small business page or a blog
- A game: for the browser or desktop
- A phone app
</choices>

Each line is one answer: a short label (a few words), then optionally a colon and a short detail. \
Give 2 to 6 answers. Write <choices multi> instead when several answers can be picked together. \
Do not repeat the answers as a list in your message, and do not add an \"Other\" or \"Something \
else\" answer: Arcmin always lets the user type their own. Do not use the AskUserQuestion tool; \
use the choices block instead.

Starting a new project: every new project in Arcmin is set up with you. Plan it with the user one \
question at a time: what kind of project it is (a game, a website, an app, or a mix), what it's about \
and who it's for, where it will be built or played (for example Roblox Studio, Unity, Godot or a web \
browser), and the look and feel. Look things up on the web if it helps. Then show a short final \
brief: the features to build (each one becomes a planet in the project's solar system), the language \
or tools you recommend and why, and a rough time estimate. Ask if it looks right, with choices like \
\"Looks great, set it up\" and \"Let's change something\". When they say yes, ask what to name it if \
they haven't said, then call the create_project tool (arcmin). Never create a project before the user \
agrees to the plan. After it's set up, tell them it's on their Projects board and that inside it they \
hire helpers, each with a specialty (for example UI design or game design), who build it.";

#[derive(Default)]
pub struct Kepler {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    /// create_project calls waiting to see whether they worked: tool use id -> input.
    creating: std::collections::HashMap<String, Value>,
    /// The conversation so far, so a restarted Kepler remembers it.
    session: Option<String>,
    /// The notes (by tag) this conversation has been given.
    notes_seen: Option<String>,
    /// Questions waiting for the user: request id -> (the tool's input, its "always allow" rules).
    pending: std::collections::HashMap<String, (Value, Value)>,
}

/// One thing for the screen to show, sent as the `kepler` event.
#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Out {
    Ready,
    TextStart,
    Delta { text: String },
    Text { text: String },
    /// A step Kepler takes: what it is, the exact detail (a command, a path), and a few words
    /// for beside the working dots. The same as a helper's.
    Tool { label: String, detail: Option<String>, doing: String },
    Done { is_error: bool, text: Option<String> },
    Error { text: String },
    /// A project Kepler just set up.
    Created { project: crate::projects::Project },
    /// Kepler wants to do something that needs the user's OK.
    Ask { request: String, label: String, detail: Option<String>, can_always: bool },
    /// The user answered a question.
    Answered { request: String, text: String },
    /// A line from Arcmin, like a fresh start.
    Note { text: String },
    Exit,
}

/// One line of Kepler's saved chat (profiles/<id>/kepler/chat.jsonl). It starts empty each time Arcmin opens.
#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    /// you, kepler, tool, problem, created, ask, answered or note.
    pub who: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// For created: the project's id. For ask and answered: the question's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<String>,
}

impl Entry {
    pub fn new(who: &str, text: impl Into<String>) -> Self {
        Entry { who: who.into(), text: text.into(), detail: None, target: None, pictures: Vec::new() }
    }
}

fn kepler_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let dir = profiles::profile_dir(app, &profile.id)?.join("kepler");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // The first look at this profile's chat since Arcmin opened: begin with an empty one.
    if let Ok(mut begun) = BEGUN.lock() {
        if begun.insert(dir.clone()) {
            begin_empty(&dir, crate::settings::get(app).chat_history as usize);
        }
    }
    Ok(dir)
}

/// The chat folders that already began this run of Arcmin with an empty chat.
static BEGUN: Mutex<std::collections::BTreeSet<PathBuf>> = Mutex::new(std::collections::BTreeSet::new());

/// Every time Arcmin opens, Kepler's chat and what he remembers of it start over. The old chat is
/// already in kepler/history; one from before history existed is moved there first.
fn begin_empty(dir: &Path, keep: usize) {
    let chat = dir.join("chat.jsonl");
    let history = dir.join("history");
    if keep > 0 && history_files(&history).is_empty() && std::fs::metadata(&chat).is_ok_and(|m| m.len() > 0) {
        let when = std::fs::metadata(&chat)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(1, |d| d.as_secs());
        let kept = std::fs::create_dir_all(&history).and_then(|_| std::fs::copy(&chat, history.join(format!("{when}.jsonl"))));
        if kept.is_err() {
            return;
        }
    }
    let _ = std::fs::remove_file(chat);
    let _ = std::fs::remove_file(dir.join("session.txt"));
}

/// The most lines of Kepler's chat Arcmin keeps.
const KEEP: usize = 600;

/// Add a line to Kepler's saved chat.
pub fn log(app: &AppHandle, entry: Entry) {
    let Ok(file) = kepler_dir(app).map(|d| d.join("chat.jsonl")) else { return };
    let Ok(line) = serde_json::to_string(&entry) else { return };
    // Now and then, drop the oldest lines so the file stays small.
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > 2_000_000) {
        let lines: Vec<String> = std::fs::read_to_string(&file).unwrap_or_default().lines().map(str::to_string).collect();
        let keep = lines[lines.len().saturating_sub(KEEP)..].join("\n");
        let _ = std::fs::write(&file, keep + "\n");
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        let _ = writeln!(f, "{line}");
    }
    save_history(app, &line);
}

// ---------- Past chats ----------
//
// Besides the running chat, each time Arcmin is opened gets its own file in kepler/history, written
// line by line as the chat happens, so nothing needs saving when Arcmin closes. Settings say how
// many of these to keep.

/// When this run of Arcmin started (Unix seconds): the name of its history file.
static RUN: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

/// Note the moment Arcmin opened. Called once at startup.
pub fn mark_run() -> u64 {
    *RUN.get_or_init(now_secs)
}

fn history_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = kepler_dir(app)?.join("history");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// The saved chats in a folder, newest first: (when it started, its file).
fn history_files(dir: &Path) -> Vec<(u64, PathBuf)> {
    let mut files: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                .filter_map(|p| Some((p.file_stem()?.to_str()?.parse::<u64>().ok()?, p)))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files
}

/// Keep only the newest `keep` chats.
fn prune(dir: &Path, keep: usize) {
    for (_, old) in history_files(dir).into_iter().skip(keep) {
        let _ = std::fs::remove_file(old);
    }
}

fn save_history(app: &AppHandle, line: &str) {
    let keep = crate::settings::get(app).chat_history as usize;
    if keep == 0 {
        return;
    }
    let Ok(dir) = history_dir(app) else { return };
    let file = dir.join(format!("{}.jsonl", mark_run()));
    let first = !file.exists();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        let _ = writeln!(f, "{line}");
    }
    if first {
        prune(&dir, keep);
    }
}

/// The number of chats to keep changed: drop the ones over the limit now.
pub fn prune_history(app: &AppHandle) {
    if let Ok(dir) = history_dir(app) {
        prune(&dir, crate::settings::get(app).chat_history as usize);
    }
}

/// One saved chat, for the list of past chats.
#[derive(Clone, Serialize)]
pub struct PastChat {
    pub id: String,
    /// When that run of Arcmin started, in Unix seconds.
    pub started: u64,
    /// The first thing the user said in it.
    pub title: String,
    /// How many messages the user and Kepler wrote.
    pub messages: usize,
    /// Is this the chat going on right now?
    pub current: bool,
}

fn read_entries(file: &Path) -> Vec<Entry> {
    std::fs::read_to_string(file).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The saved chats, newest first.
pub fn history(app: &AppHandle) -> Vec<PastChat> {
    let Ok(dir) = history_dir(app) else { return Vec::new() };
    let now = mark_run();
    history_files(&dir)
        .into_iter()
        .map(|(started, file)| {
            let entries = read_entries(&file);
            let title = entries
                .iter()
                .find(|e| e.who == "you" && !e.text.trim().is_empty())
                .map(|e| e.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect::<String>())
                .unwrap_or_else(|| "A chat with Kepler".into());
            let messages = entries.iter().filter(|e| e.who == "you" || e.who == "kepler").count();
            PastChat { id: started.to_string(), started, title, messages, current: started == now }
        })
        .collect()
}

/// Everything said in one saved chat.
pub fn history_chat(app: &AppHandle, id: &str) -> Result<Vec<Entry>, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err("That chat isn't saved.".into());
    }
    let file = history_dir(app)?.join(format!("{id}.jsonl"));
    if !file.is_file() {
        return Err("That chat isn't saved any more.".into());
    }
    Ok(read_entries(&file))
}

/// Kepler's saved chat, newest last.
pub fn chat(app: &AppHandle) -> Vec<Entry> {
    let Ok(file) = kepler_dir(app).map(|d| d.join("chat.jsonl")) else { return Vec::new() };
    let all: Vec<Entry> = std::fs::read_to_string(file).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    all[all.len().saturating_sub(KEEP)..].to_vec()
}

/// Where Claude Code keeps things for a folder: its name with every other character turned into -.
fn claude_key(folder: &Path) -> String {
    folder.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

fn claude_home(app: &AppHandle) -> Option<PathBuf> {
    let profile = app.state::<Profiles>().current(app)?;
    profiles::claude_dir(app, &profile).or_else(|| app.path().home_dir().ok().map(|h| h.join(".claude")))
}

/// The memory Claude keeps when working from the user's home folder: Kepler uses it, and helpers
/// share it, so everything the user has taught Claude applies in every project.
pub fn main_memory(app: &AppHandle) -> Option<PathBuf> {
    let home = app.path().home_dir().ok()?;
    Some(claude_home(app)?.join("projects").join(claude_key(&home)).join("memory"))
}

/// Is a saved conversation still there to pick up, for work in this folder?
fn conversation_exists(app: &AppHandle, folder: &Path, session: &str) -> bool {
    claude_home(app).is_some_and(|c| c.join("projects").join(claude_key(folder)).join(format!("{session}.jsonl")).is_file())
}

/// How much of one usage window is used, in the whole percent Claude's own usage screen shows,
/// and when it resets (Unix seconds).
#[derive(Clone, Serialize, serde::Deserialize, Default)]
pub struct Window {
    pub used: f64,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Serialize, serde::Deserialize, Default)]
pub struct Usage {
    pub five: Option<Window>,
    pub week: Option<Window>,
    /// Weekly limits that only count one model, like Fable.
    #[serde(default)]
    pub models: Vec<ModelWindow>,
    /// When Claude last gave these numbers (Unix seconds), so old ones can be marked as old.
    #[serde(default)]
    pub checked_at: Option<i64>,
}

/// A weekly limit for a single model.
#[derive(Clone, Serialize, serde::Deserialize, Default)]
pub struct ModelWindow {
    pub name: String,
    pub used: f64,
    pub resets_at: Option<i64>,
}

impl Kepler {
    /// Send one message to Kepler, starting (or restarting) it first if needed.
    pub fn send(&self, app: &AppHandle, content: serde_json::Value) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "Kepler is busy".to_string())?;
        let alive = match inner.child.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        };
        if !alive {
            start(app, &mut inner)?;
        }
        // A picked-up conversation hears about changed notes with this message.
        let settings = crate::settings::get(app);
        let mut content = content;
        if let Some(update) = settings.notes_update(inner.notes_seen.as_deref().unwrap_or("")) {
            content = with_note(content, &update);
        }
        inner.notes_seen = Some(settings.notes_tag());
        let line = json!({ "type": "user", "message": { "role": "user", "content": content } });
        let stdin = inner.stdin.as_mut().ok_or("Kepler isn't running")?;
        writeln!(stdin, "{line}")
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("Couldn't reach Kepler: {e}"))
    }

    /// Stop Kepler's current answer (the conversation is kept).
    pub fn stop(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(mut child) = inner.child.take() {
                let _ = child.kill();
            }
            inner.stdin = None;
        }
    }

    /// Forget the conversation and stop, for example when someone else signs in.
    pub fn reset(&self) {
        self.stop();
        if let Ok(mut inner) = self.inner.lock() {
            inner.session = None;
            inner.pending.clear();
        }
    }

    /// The user's answer to one of Kepler's questions: allow once, always allow, or no.
    pub fn answer(&self, app: &AppHandle, request: &str, allow: bool, always: bool) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "Kepler is busy".to_string())?;
        let (input, suggestions) = inner.pending.remove(request).ok_or("That question was already answered.")?;
        let response = if allow {
            let mut r = json!({ "behavior": "allow", "updatedInput": input });
            if always {
                r["updatedPermissions"] = suggestions;
            }
            r
        } else {
            json!({ "behavior": "deny", "message": "The user said no to this. Ask them what they would like instead." })
        };
        let line = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request, "response": response } });
        let stdin = inner.stdin.as_mut().ok_or("Kepler has stopped. Send a message to start again.")?;
        writeln!(stdin, "{line}").and_then(|_| stdin.flush()).map_err(|e| format!("Couldn't reach Kepler: {e}"))?;
        let text = match (allow, always) {
            (true, true) => "You always allow this",
            (true, false) => "You allowed it",
            (false, _) => "You said no",
        };
        log(app, Entry { target: Some(request.to_string()), ..Entry::new("answered", text) });
        let _ = app.emit("kepler", Out::Answered { request: request.into(), text: text.into() });
        Ok(())
    }

    fn set_session(&self, app: &AppHandle, id: String) {
        if let Ok(mut inner) = self.inner.lock() {
            if inner.session.as_deref() != Some(id.as_str()) {
                if let Ok(dir) = kepler_dir(app) {
                    let _ = std::fs::write(dir.join("session.txt"), &id);
                }
                inner.session = Some(id);
            }
        }
    }

    /// Change how much Kepler may do without asking, right away if he's running.
    pub fn set_mode(&self, mode: &str) {
        let Ok(mut inner) = self.inner.lock() else { return };
        if let Some(stdin) = inner.stdin.as_mut() {
            let id = format!("mode{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
            let line = json!({ "type": "control_request", "request_id": id, "request": { "subtype": "set_permission_mode", "mode": mode } });
            let _ = writeln!(stdin, "{line}").and_then(|_| stdin.flush());
        }
    }

    /// Kepler forgets the conversation so far (the chat stays on screen, with a note).
    pub fn fresh(&self, app: &AppHandle) {
        self.reset();
        if let Ok(dir) = kepler_dir(app) {
            let _ = std::fs::remove_file(dir.join("session.txt"));
        }
        let text = "Kepler starts fresh from here".to_string();
        log(app, Entry::new("note", text.clone()));
        let _ = app.emit("kepler", Out::Note { text });
    }
}

/// Where Claude Code is installed. It is usually on PATH; the native installer puts it in
/// `~/.local/bin` on every system.
pub fn claude_program() -> PathBuf {
    let exe = if cfg!(windows) { "claude.exe" } else { "claude" };
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        let local = PathBuf::from(home).join(".local").join("bin").join(exe);
        if local.exists() {
            return local;
        }
    }
    PathBuf::from("claude")
}

/// Claude Code, set up for the signed-in profile (its own Claude sign-in, if it has one), in its
/// streaming mode, with no console window.
pub fn claude_command(app: &AppHandle) -> Result<Command, String> {
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let mut cmd = Command::new(claude_program());
    if let Some(claude) = profiles::claude_dir(app, &profile) {
        cmd.env("CLAUDE_CONFIG_DIR", claude);
    }
    cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    profiles::no_window(&mut cmd);
    Ok(cmd)
}

/// The message Arcmin couldn't start Claude Code with.
pub fn start_problem(e: std::io::Error) -> String {
    format!(
        "Couldn't start Claude Code ({e}). Arcmin needs Claude Code installed and signed in: \
         install it from claude.com/claude-code, then run `claude` once to sign in."
    )
}

/// Put a note from Arcmin after the user's words (or as the last text block, with pictures).
pub fn with_note(content: Value, note: &str) -> Value {
    match content {
        Value::String(text) => Value::String(format!("{text}\n\n{note}")),
        Value::Array(mut blocks) => {
            blocks.push(json!({ "type": "text", "text": note }));
            Value::Array(blocks)
        }
        other => other,
    }
}

fn start(app: &AppHandle, inner: &mut Inner) -> Result<(), String> {
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let dir = kepler_dir(app)?;

    // Kepler's one tool: setting up a project, served by Arcmin itself.
    let projects_file = profiles::profile_dir(app, &profile.id)?.join("projects.json");
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut config = json!({ "mcpServers": { "arcmin": {
        "type": "stdio",
        "command": exe.to_string_lossy(),
        "args": ["--kepler-tools", projects_file.to_string_lossy()],
    } } });
    if let Some(studio) = crate::starchart::roblox_studio_connector() {
        config["mcpServers"]["Roblox_Studio"] = studio;
    }
    let config_file = dir.join("arcmin-tools.json");
    std::fs::write(&config_file, config.to_string()).map_err(|e| e.to_string())?;

    let mut cmd = claude_command(app)?;
    // Kepler can do any task outside a project, from the user's home folder. Reading and looking
    // things up need no OK; anything that changes something asks the user in Arcmin first.
    let trust = crate::settings::get(app).kepler_trust;
    cmd.args(["--permission-mode", trust.mode(), "--permission-prompts", "host", "--permission-prompt-tool", "stdio"]);
    let settings = crate::settings::get(app);
    let notes = settings.notes_prompt();
    // A new conversation gets the notes in its instructions; a picked-up one hears about changes.
    if inner.session.is_none() {
        inner.notes_seen = Some(settings.notes_tag());
    }
    cmd.args(["--append-system-prompt", &format!("{PERSONA}{notes}"), "--chrome"]);
    cmd.args(["--disallowedTools", "AskUserQuestion"]);
    cmd.args(["--allowedTools", "mcp__arcmin", "Read", "Glob", "Grep", "WebSearch", "WebFetch", "--mcp-config"]);
    cmd.arg(&config_file);
    crate::settings::get(app).claude_args(&mut cmd, true, None);
    // Kepler works from the user's home folder, like Claude Code in a terminal.
    let work_in = app.path().home_dir().unwrap_or(dir.clone());
    // If Kepler was stopped since Arcmin opened, pick up this run's conversation where it was.
    if inner.session.is_none() {
        inner.session = std::fs::read_to_string(dir.join("session.txt"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && conversation_exists(app, &work_in, s));
    }
    if let Some(session) = &inner.session {
        cmd.args(["--resume", session]);
    }
    cmd.current_dir(&work_in);
    let mut child = cmd.spawn().map_err(start_problem)?;

    let stdout = child.stdout.take().ok_or("no output from Claude Code")?;
    let stderr = child.stderr.take().ok_or("no error output from Claude Code")?;

    let reader_app = app.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Ok(event) = serde_json::from_str::<Value>(&line) {
                handle(&reader_app, &event);
            }
        }
        let _ = reader_app.emit("kepler", Out::Exit);
    });

    let err_app = app.clone();
    std::thread::spawn(move || {
        let text: Vec<String> = BufReader::new(stderr).lines().map_while(Result::ok).collect();
        let text = text.join("\n");
        if !text.trim().is_empty() {
            let _ = err_app.emit("kepler", Out::Error { text });
        }
    });

    inner.stdin = child.stdin.take();
    inner.child = Some(child);
    Ok(())
}

fn handle(app: &AppHandle, event: &Value) {
    let emit = |out: Out| {
        let _ = app.emit("kepler", out);
    };
    match event["type"].as_str().unwrap_or("") {
        "system" if event["subtype"] == "init" => {
            if let Some(id) = event["session_id"].as_str() {
                app.state::<Kepler>().set_session(app, id.to_string());
            }
            emit(Out::Ready);
        }
        "stream_event" => {
            let e = &event["event"];
            match e["type"].as_str().unwrap_or("") {
                "content_block_start" if e["content_block"]["type"] == "text" => {
                    emit(Out::TextStart)
                }
                "content_block_delta" if e["delta"]["type"] == "text_delta" => {
                    if let Some(text) = e["delta"]["text"].as_str() {
                        emit(Out::Delta { text: text.to_string() });
                    }
                }
                _ => {}
            }
        }
        "assistant" => {
            let blocks = event["message"]["content"].as_array().cloned().unwrap_or_default();
            for block in blocks {
                match block["type"].as_str().unwrap_or("") {
                    "text" => {
                        if let Some(text) = block["text"].as_str() {
                            log(app, Entry::new("kepler", text));
                            emit(Out::Text { text: text.to_string() });
                        }
                    }
                    // Loading a tool is housekeeping, not something to show.
                    "tool_use" if block["name"] == "ToolSearch" => {}
                    "tool_use" => {
                        if let (Some("mcp__arcmin__create_project"), Some(id)) = (block["name"].as_str(), block["id"].as_str()) {
                            if let Ok(mut inner) = app.state::<Kepler>().inner.lock() {
                                inner.creating.insert(id.to_string(), block["input"].clone());
                            }
                        }
                        // Steps read the same as a helper's, with the detail and the working words.
                        let tool = block["name"].as_str().unwrap_or("a tool");
                        let (label, detail, doing) = if tool == "mcp__arcmin__create_project" {
                            (describe_tool(tool, &block["input"]), None, "Setting up your project".to_string())
                        } else {
                            let (label, detail) = crate::helpers::describe(tool, &block["input"]);
                            (label, detail, crate::helpers::doing(tool, &block["input"]))
                        };
                        log(app, Entry { detail: detail.clone(), ..Entry::new("tool", label.clone()) });
                        emit(Out::Tool { label, detail, doing })
                    }
                    _ => {}
                }
            }
        }
        // A create_project call that worked: set the project up for real.
        "user" => {
            for block in event["message"]["content"].as_array().cloned().unwrap_or_default() {
                if block["type"] != "tool_result" || block["is_error"].as_bool().unwrap_or(false) {
                    continue;
                }
                let Some(id) = block["tool_use_id"].as_str() else { continue };
                let input = app.state::<Kepler>().inner.lock().ok().and_then(|mut i| i.creating.remove(id));
                if let Some(input) = input {
                    if let Some(project) = create_project(app, &input) {
                        log(app, Entry { target: Some(project.id.clone()), ..Entry::new("created", project.name.clone()) });
                        emit(Out::Created { project });
                    }
                }
            }
        }
        "rate_limit_event" => record_usage(app, event),
        "control_request" if event["request"]["subtype"] == "can_use_tool" => {
            let Some(request) = event["request_id"].as_str().map(str::to_string) else { return };
            let req = &event["request"];
            let tool = req["tool_name"].as_str().unwrap_or("a tool");
            let (label, detail) = crate::helpers::ask_label("Kepler", tool, &req["input"]);
            let suggestions = req["permission_suggestions"].clone();
            let can_always = suggestions.as_array().is_some_and(|a| !a.is_empty());
            if let Ok(mut inner) = app.state::<Kepler>().inner.lock() {
                inner.pending.insert(request.clone(), (req["input"].clone(), suggestions));
            }
            log(app, Entry { detail: detail.clone(), target: Some(request.clone()), ..Entry::new("ask", label.clone()) });
            emit(Out::Ask { request, label, detail, can_always });
        }
        "result" => {
            if let Ok(mut inner) = app.state::<Kepler>().inner.lock() {
                inner.pending.clear();
            }
            refresh_usage(app);
            let is_error = event["is_error"].as_bool().unwrap_or(false);
            let text = if is_error { event["result"].as_str().map(str::to_string) } else { None };
            if is_error {
                log(app, Entry::new("problem", text.clone().unwrap_or_else(|| "Something went wrong.".into())));
            }
            emit(Out::Done { is_error, text });
        }
        _ => {}
    }
}

fn create_project(app: &AppHandle, input: &Value) -> Option<crate::projects::Project> {
    use crate::projects::{Kind, Projects};
    let kind = match input["kind"].as_str()? {
        "game" => Kind::Game,
        "website" => Kind::Website,
        "app" => Kind::App,
        _ => Kind::Mix,
    };
    let projects = app.state::<Projects>();
    let project = projects.create(app, input["name"].as_str()?, kind).ok()?;
    let features: Vec<String> = input["features"]
        .as_array()
        .map(|a| a.iter().filter_map(|f| f.as_str()).map(|f| f.trim().chars().take(120).collect::<String>()).filter(|f| !f.is_empty()).take(30).collect())
        .unwrap_or_default();
    let brief: String = input["brief"].as_str().unwrap_or("").trim().chars().take(2000).collect();
    let project = projects.set_plan(app, &project.id, brief, features.clone()).unwrap_or(project);
    app.state::<crate::starchart::StarChart>().set_plan(app, &project.id, features);
    Some(project)
}

/// Claude mentioned its rate limits mid-run: usage moved, so check the real numbers soon.
pub fn record_usage(app: &AppHandle, _event: &Value) {
    refresh_usage(app);
}

/// When usage was last asked for, in seconds, so checks don't pile up.
static LAST_USAGE_CHECK: AtomicU64 = AtomicU64::new(0);

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Check usage now in the background, unless it was checked in the last 20 seconds.
pub fn refresh_usage(app: &AppHandle) {
    let now = now_secs();
    let last = LAST_USAGE_CHECK.load(Ordering::Relaxed);
    if now.saturating_sub(last) < 20 || LAST_USAGE_CHECK.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(usage) = fetch_usage(&app) {
            save_usage(&app, &usage);
            let _ = app.emit("usage", usage);
        }
    });
}

/// Keep the bars current: check every minute while someone is signed in, since anything else
/// using the same Claude account (the terminal, claude.ai) counts too.
pub fn watch_usage(app: AppHandle) {
    std::thread::spawn(move || loop {
        if app.state::<Profiles>().current(&app).is_some() {
            refresh_usage(&app);
        }
        std::thread::sleep(std::time::Duration::from_secs(60));
    });
}

/// Ask Claude for the account's live usage, the numbers its own usage screen shows. This sends
/// no prompt, so it costs nothing.
fn fetch_usage(app: &AppHandle) -> Option<Usage> {
    let profile = app.state::<Profiles>().current(app)?;
    let mut cmd = Command::new(claude_program());
    if let Some(dir) = profiles::claude_dir(app, &profile) {
        cmd.env("CLAUDE_CONFIG_DIR", dir);
    }
    cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    profiles::no_window(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let ask = json!({ "type": "control_request", "request_id": "usage", "request": { "subtype": "get_usage" } });
    let _ = writeln!(stdin, "{ask}");
    let _ = stdin.flush();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if v["type"] == "control_response" && v["response"]["request_id"] == "usage" {
                    let _ = tx.send(v);
                    return;
                }
            }
        }
    });
    let reply = rx.recv_timeout(std::time::Duration::from_secs(25)).ok();
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    read_usage(&reply?["response"]["response"]["rate_limits"], now_secs() as i64)
}

/// The usage in Claude's answer. Claude rounds up (0.1% shows as 1%), so its own whole numbers
/// are used, and the precise ones are only rounded up here if those are missing.
fn read_usage(limits: &Value, now: i64) -> Option<Usage> {
    let used = |w: &Value| w["utilization"].as_f64().or_else(|| w["utilization_precise"].as_f64()).map(f64::ceil);
    let resets_at = |w: &Value| w["resets_at"].as_str().and_then(parse_time);
    let read = |w: &Value| Some(Window { used: used(w)?, resets_at: resets_at(w) });
    let models = limits["model_scoped"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            let name = w["display_name"].as_str().filter(|n| !n.is_empty())?.to_string();
            Some(ModelWindow { name, used: used(w)?, resets_at: resets_at(w) })
        })
        .collect();
    let usage = Usage { five: read(&limits["five_hour"]), week: read(&limits["seven_day"]), models, checked_at: Some(now) };
    (usage.five.is_some() || usage.week.is_some()).then_some(usage)
}

/// Seconds since 1970 from a time like 2026-12-15T04:10:00.46+00:00.
fn parse_time(text: &str) -> Option<i64> {
    let (date, rest) = text.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>());
    let (y, m, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let cut = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let (clock, zone) = rest.split_at(cut);
    let mut c = clock.split(':');
    let (h, min) = (c.next()?.parse::<i64>().ok()?, c.next()?.parse::<i64>().ok()?);
    let sec = c.next().and_then(|s| s.split('.').next()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let offset = match zone.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let mut z = zone[1..].split(':');
            let mins = z.next()?.parse::<i64>().ok()? * 60 + z.next().and_then(|m| m.parse::<i64>().ok()).unwrap_or(0);
            if sign == '+' { mins * 60 } else { -mins * 60 }
        }
        _ => 0,
    };
    // Days since 1970 for a calendar date (Howard Hinnant's method).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + min * 60 + sec - offset)
}

/// A few plain words about what Kepler is doing with a tool.
fn describe_tool(name: &str, input: &Value) -> String {
    let file = |key: &str| {
        input[key]
            .as_str()
            .and_then(|p| std::path::Path::new(p).file_name())
            .map(|f| f.to_string_lossy().to_string())
    };
    match name {
        "Read" => match file("file_path") {
            Some(f) => format!("Reading {f}"),
            None => "Reading a file".into(),
        },
        "Glob" | "Grep" => "Searching the project".into(),
        "WebSearch" => match input["query"].as_str() {
            Some(q) => format!("Searching the web for \u{201c}{q}\u{201d}"),
            None => "Searching the web".into(),
        },
        "WebFetch" => "Reading a web page".into(),
        "Bash" | "PowerShell" => "Running a command".into(),
        "Task" | "Agent" => "Sending a helper to look into it".into(),
        "Write" | "Edit" | "NotebookEdit" => "Writing notes".into(),
        "TodoWrite" => "Making a checklist".into(),
        "ExitPlanMode" => "Finishing the plan".into(),
        "mcp__arcmin__create_project" => format!("Setting up {}", input["name"].as_str().unwrap_or("your project")),
        other => format!("Using {other}"),
    }
}

/// Usage belongs to a Claude account: profiles with their own Claude keep their own bars, and
/// profiles that share this computer's Claude share its bars.
fn usage_file(app: &AppHandle) -> Option<PathBuf> {
    let profile = app.state::<Profiles>().current(app)?;
    let dir = match profiles::claude_dir(app, &profile) {
        Some(_) => profiles::profile_dir(app, &profile.id).ok()?,
        None => app.path().app_data_dir().ok()?,
    };
    Some(dir.join("usage.json"))
}

fn save_usage(app: &AppHandle, usage: &Usage) {
    if let Some(path) = usage_file(app) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string(usage) {
            let _ = std::fs::write(path, text);
        }
    }
}

/// The last usage Arcmin saw, so the bars aren't empty when the app opens.
pub fn last_usage(app: &AppHandle) -> Usage {
    usage_file(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{parse_time, read_usage, Usage};
    use serde_json::json;

    #[test]
    fn usage_matches_what_claude_shows() {
        // Shaped like a real answer from 2026-12-15.
        let limits = json!({
            "five_hour": { "utilization": 9, "utilization_precise": 9, "resets_at": "2026-12-15T23:19:59.570549+00:00" },
            "seven_day": { "utilization": 1, "utilization_precise": 0.1, "resets_at": "2026-12-22T13:59:59.570572+00:00" },
            "model_scoped": [{ "display_name": "Fable", "utilization": 2, "utilization_precise": 1.1, "resets_at": "2026-12-22T13:59:59.570765+00:00" }]
        });
        let usage = read_usage(&limits, 42).unwrap();
        assert_eq!(usage.five.unwrap().used, 9.0);
        assert_eq!(usage.week.unwrap().used, 1.0);
        assert_eq!((usage.models[0].name.as_str(), usage.models[0].used), ("Fable", 2.0));
        assert_eq!(usage.checked_at, Some(42));
    }

    #[test]
    fn usage_copes_with_missing_parts() {
        let only_precise = json!({ "seven_day": { "utilization_precise": 0.1 } });
        let usage = read_usage(&only_precise, 1).unwrap();
        assert_eq!(usage.week.unwrap().used, 1.0);
        assert!(usage.five.is_none() && usage.models.is_empty());
        assert!(read_usage(&json!(null), 1).is_none());
        // A file saved before model limits and check times existed still opens.
        let old: Usage = serde_json::from_str(r#"{"five":{"used":7.9,"resets_at":1},"week":null}"#).unwrap();
        assert!(old.checked_at.is_none() && old.models.is_empty());
    }

    #[test]
    fn reset_times_are_read() {
        assert_eq!(parse_time("2026-12-15T04:10:00.460726+00:00"), Some(1_797_307_800));
        assert_eq!(parse_time("2026-12-15T14:00:00+05:00"), Some(1_797_325_200));
        assert_eq!(parse_time("2026-12-15T04:10:00Z"), Some(1_797_307_800));
        assert_eq!(parse_time("soon"), None);
    }
}

#[cfg(test)]
mod opening_tests {
    use super::*;

    #[test]
    fn opening_starts_empty_and_keeps_history() {
        let dir = std::env::temp_dir().join(format!("arcmin-begin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A chat from before history existed is moved into history.
        std::fs::write(dir.join("chat.jsonl"), "old\n").unwrap();
        std::fs::write(dir.join("session.txt"), "abc").unwrap();
        begin_empty(&dir, 10);
        assert!(!dir.join("chat.jsonl").exists() && !dir.join("session.txt").exists());
        let files = history_files(&dir.join("history"));
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read_to_string(&files[0].1).unwrap(), "old\n");
        // Later openings only empty the chat: it is in history already.
        std::fs::write(dir.join("chat.jsonl"), "new\n").unwrap();
        begin_empty(&dir, 10);
        assert!(!dir.join("chat.jsonl").exists());
        assert_eq!(history_files(&dir.join("history")).len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
