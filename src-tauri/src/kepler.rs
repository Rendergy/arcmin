//! Kepler: the guide in the Dashboard Manager.
//!
//! Kepler is the user's own Claude Code, run in the background in its streaming mode. Arcmin writes
//! each message to its input and reads every event it prints, then forwards the parts the screen
//! needs: text as it is written, what Kepler is looking at, when it is done, and the user's
//! 5-hour and weekly usage.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::profiles::{self, Profiles};

/// Who Kepler is. Added to Claude Code's own instructions, never replacing them.
const PERSONA: &str = "You are Kepler, the guide in the Dashboard Manager inside Arcmin. Arcmin is a \
desktop app where teams of AI helpers build software projects, and each project is shown as a \
solar system that grows while they work. Your job here is only to plan new projects, answer \
questions, help the user set things up, and diagnose problems in their other projects. You do \
not build projects yourself: building happens inside each project, by its helpers. Many people \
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
use the choices block instead.";

#[derive(Default)]
pub struct Kepler {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    /// The conversation so far, so a restarted Kepler remembers it.
    session: Option<String>,
}

/// One thing for the screen to show, sent as the `kepler` event.
#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Out {
    Ready,
    TextStart,
    Delta { text: String },
    Text { text: String },
    Tool { label: String },
    Done { is_error: bool, text: Option<String> },
    Error { text: String },
    Exit,
}

/// How much of one usage window is used, in percent, and when it resets (Unix seconds).
#[derive(Clone, Serialize, serde::Deserialize, Default)]
pub struct Window {
    pub used: f64,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Serialize, serde::Deserialize, Default)]
pub struct Usage {
    pub five: Option<Window>,
    pub week: Option<Window>,
}

impl Kepler {
    /// Send one message to Kepler, starting (or restarting) it first if needed.
    pub fn send(&self, app: &AppHandle, text: &str) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "Kepler is busy".to_string())?;
        let alive = match inner.child.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        };
        if !alive {
            start(app, &mut inner)?;
        }
        let line = json!({ "type": "user", "message": { "role": "user", "content": text } });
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
        }
    }

    fn set_session(&self, id: String) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.session = Some(id);
        }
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

fn start(app: &AppHandle, inner: &mut Inner) -> Result<(), String> {
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let dir = profiles::profile_dir(app, &profile.id)?.join("kepler");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let mut cmd = claude_command(app)?;
    cmd.args([
        "--permission-mode",
        "plan",
        "--append-system-prompt",
        PERSONA,
        "--disallowedTools",
        "AskUserQuestion",
    ]);
    if let Some(session) = &inner.session {
        cmd.args(["--resume", session]);
    }
    cmd.current_dir(&dir);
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
                app.state::<Kepler>().set_session(id.to_string());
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
                            emit(Out::Text { text: text.to_string() });
                        }
                    }
                    "tool_use" => emit(Out::Tool {
                        label: describe_tool(
                            block["name"].as_str().unwrap_or("a tool"),
                            &block["input"],
                        ),
                    }),
                    _ => {}
                }
            }
        }
        "rate_limit_event" => record_usage(app, event),
        "result" => {
            let is_error = event["is_error"].as_bool().unwrap_or(false);
            let text = if is_error { event["result"].as_str().map(str::to_string) } else { None };
            emit(Out::Done { is_error, text });
        }
        _ => {}
    }
}

/// Update the 5-hour and weekly bars from a `rate_limit_event`.
pub fn record_usage(app: &AppHandle, event: &Value) {
    let windows = &event["rate_limit_info"]["unifiedWindows"];
    let read = |w: &Value| -> Option<Window> {
        let used = w["utilization"].as_f64()? * 100.0;
        Some(Window { used, resets_at: w["resetsAt"].as_i64() })
    };
    let usage = Usage { five: read(&windows["five_hour"]), week: read(&windows["seven_day"]) };
    if usage.five.is_some() || usage.week.is_some() {
        save_usage(app, &usage);
        let _ = app.emit("usage", usage);
    }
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
