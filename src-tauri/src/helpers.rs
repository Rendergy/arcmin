//! Helpers: the people who build a project.
//!
//! Each helper is the user's own Claude Code, working in the project's folder with a name of its
//! own. Arcmin writes the user's messages to it and reads everything it prints. When the helper
//! wants to do something that needs the user's OK (run a command, change a file), Claude Code asks
//! Arcmin instead of a terminal, and Arcmin shows the question on screen: allow once, always allow
//! in this project (saved in the project's own Claude Code settings), or no.
//!
//! Every helper's conversation is saved, one line per entry, so it is still there next time, and
//! its Claude Code session is resumed so the helper remembers it too.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::copies;
use crate::kepler;
use crate::profiles::{self, Profiles};
use crate::projects::Projects;
use crate::starchart::{self, StarChart};

/// Claude Code tools that have no use inside Arcmin (schedules, cloud sessions, its own worktrees and
/// review screens). Every tool's description is read again at every step, so they're left out.
const NOT_FOR_HELPERS: [&str; 14] = [
    "CronCreate", "CronDelete", "CronList", "ScheduleWakeup", "RemoteTrigger", "PushNotification", "DesignSync", "EnterWorktree",
    "ExitWorktree", "ReportFindings", "ListAgents", "SendToProject", "SendToProjectContext", "McpTaskCheck",
];

/// How long (in letters) Claude Code's list of skills may be. This short, it gives their names without
/// the descriptions: a helper can still open any of them.
const SKILL_LIST: &str = "4000";

const NAMES: [&str; 64] = [
    "Mia", "Leo", "Ava", "Noah", "Zoe", "Eli", "Nora", "Theo", "Ivy", "Owen", "Ruby", "Finn", "Luna", "Kai", "Hazel",
    "Milo", "Iris", "Jude", "Cleo", "Arlo", "Maya", "Ezra", "Lena", "Silas", "Rosa", "Jonah", "Wren", "Felix", "Ada",
    "Hugo", "June", "Omar", "Elsa", "Nico", "Tess", "Rory", "Lila", "Sami", "Vera", "Otis", "Pia", "Remy", "Dina",
    "Cyrus", "Esme", "Malik", "Greta", "Tobias", "Anya", "Marco", "Sana", "Callum", "Freya", "Diego", "Hana", "Ravi",
    "Ines", "Bram", "Lucia", "Kenji", "Amara", "Dmitri", "Talia", "Yusuf",
];

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Helper {
    pub id: String,
    pub name: String,
    pub hue: u16,
    pub created: u64,
    /// The Claude Code conversation to pick up again.
    #[serde(default)]
    pub session: Option<String>,
    /// What the user hired them for, like "UI design".
    #[serde(default)]
    pub specialty: Option<String>,
    /// The notes (by tag) they've been given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_seen: Option<String>,
    /// Their own copy of the project (a git worktree), when they have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<String>,
    /// Their notes from the planet they just finished. While this is set, their next message starts a
    /// new conversation with these notes, instead of carrying the whole old one along.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<String>,
}

/// A helper as the screen sees it: who, and what they're up to right now.
#[derive(Serialize)]
pub struct HelperView {
    #[serde(flatten)]
    pub helper: Helper,
    pub working: bool,
    pub waiting: bool,
}

/// One saved line of a helper's conversation.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Entry {
    /// "you", "helper", "tool", "ask", "note" or "problem".
    pub who: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// For "ask": the question's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// Pictures sent with the message (saved files).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<String>,
}

/// A helper's conversation, and which of its questions still need an answer.
#[derive(Serialize)]
pub struct Chat {
    pub entries: Vec<Entry>,
    pub open: Vec<String>,
    pub working: bool,
    /// How many older lines were left out (the screen only asks for the newest ones).
    pub earlier: usize,
}

impl Chat {
    /// Keep only the newest `last` lines. A long conversation would otherwise fill the window
    /// with thousands of rows and slow all of Arcmin down.
    pub fn newest(mut self, last: usize) -> Chat {
        let cut = self.entries.len().saturating_sub(last);
        self.entries.drain(..cut);
        self.earlier += cut;
        self
    }
}

/// One thing for the screen, sent as the `helper` event.
#[derive(Clone, Serialize)]
pub struct Event {
    pub project: String,
    pub helper: String,
    #[serde(flatten)]
    pub out: Out,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Out {
    TextStart,
    Delta { text: String },
    Text { text: String },
    Tool { label: String, detail: Option<String>, doing: String },
    Ask { request: String, label: String, detail: Option<String>, can_always: bool },
    Answered { request: String, text: String },
    Note { text: String },
    Done { is_error: bool, text: Option<String> },
    Problem { text: String },
    /// The helper's specialty changed.
    Specialty { text: String },
    /// Arcmin sent the helper a message for the user (like their final mockup pick).
    Started { note: String },
    Exit,
}

struct Pending {
    input: Value,
    suggestions: Value,
}

struct Run {
    project: String,
    child: Child,
    stdin: ChildStdin,
    busy: bool,
    pending: HashMap<String, Pending>,
    /// Star Chart tool calls waiting to see whether they worked: tool use id -> (tool, input).
    chart: HashMap<String, (String, Value)>,
    /// For a helper with their own copy: (the project folder, their copy).
    copy: Option<(PathBuf, PathBuf)>,
    /// How many times in a row Arcmin asked them to sort out a clash with teammates' work.
    clashes: u8,
    /// How much conversation they read at their last step, in tokens.
    context: u64,
    /// A planet they finished, until the turn it was finished in has ended well.
    finished: Option<Finished>,
    /// Set when Arcmin swaps this run for a new one: its ending is then not news.
    replaced: Arc<AtomicBool>,
    /// They've been told their chat is getting long.
    nudged: bool,
    /// They've been asked to write handoff notes with their next finished planet.
    asked_notes: bool,
    /// Whether they have the Roblox Studio tools.
    roblox: bool,
    /// The message they're writing right now, and how much of it the screen has.
    writing: String,
    shown: usize,
}

/// What a helper says about a planet they finished, from the planet-done block in their message.
#[derive(Debug, PartialEq)]
struct PlanetDone {
    summary: String,
    notes: String,
    health: Option<u64>,
    carry_on: bool,
}

const DONE_OPEN: &str = "<planet-done";
const DONE_CLOSE: &str = "</planet-done>";

/// Take the planet-done block out of a message: the text for the user, and what the block said.
fn split_done(text: &str) -> (String, Option<PlanetDone>) {
    let (mut shown, mut done, mut rest) = (String::new(), None, text);
    while let Some(start) = rest.find(DONE_OPEN) {
        shown.push_str(&rest[..start]);
        let block = &rest[start..];
        let end = block.find(DONE_CLOSE);
        let inner = &block[..end.unwrap_or(block.len())];
        rest = end.map(|e| &block[e + DONE_CLOSE.len()..]).unwrap_or("");
        let Some((tag, body)) = inner.split_once('>') else { continue };
        let value = |key: &str| tag.split(&format!("{key}=\"")).nth(1).and_then(|v| v.split('"').next()).map(str::trim);
        let (summary, notes) = body.trim().split_once('\n').unwrap_or((body.trim(), ""));
        done = Some(PlanetDone {
            summary: summary.trim().to_string(),
            notes: notes.trim().chars().take(6000).collect(),
            health: value("health").and_then(|v| v.trim_end_matches('%').parse().ok()),
            carry_on: value("carry-on").is_some_and(|v| v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true")),
        });
    }
    shown.push_str(rest);
    (shown.trim().to_string(), done)
}

/// How much of a message that's still being written can go on screen: up to a planet-done block, or
/// the beginning of what may become one.
fn showable(text: &str) -> &str {
    if let Some(start) = text.find(DONE_OPEN) {
        return &text[..start];
    }
    match text.rfind('<') {
        Some(i) if DONE_OPEN.starts_with(&text[i..]) => &text[..i],
        _ => text,
    }
}

fn mentions_roblox(text: &str) -> bool {
    text.to_lowercase().contains("roblox")
}

/// What a helper said when they finished a planet.
struct Finished {
    handoff: String,
    /// The user wants them to go on to the next planet without being asked again.
    carry_on: bool,
}

/// A shorter conversation than this (in tokens) is kept after a planet: starting over means reading
/// the project again, which would cost more than it saves.
const FRESH_FROM: u64 = 100_000;

/// FRESH_FROM, or what ARCMIN_FRESH_FROM says (for trying this out in a small project).
fn fresh_from() -> u64 {
    std::env::var("ARCMIN_FRESH_FROM").ok().and_then(|v| v.parse().ok()).unwrap_or(FRESH_FROM)
}

/// From here on (in tokens), a helper in the middle of a planet is reminded to wrap it up.
const LONG_CHAT: u64 = 150_000;

const ASK_NOTES: &str = "(From Arcmin, not the user: this conversation is getting long, so Arcmin may start you a new one after a \
planet. From now on, whenever you finish a planet, add handoff notes for yourself in the planet-done block, under the summary \
line and under 400 words: what's built and in which files, how to run and test it, decisions and why, what the user likes and \
dislikes, anything unfinished or waiting, and what they still want next.)";

const CARRY_ON: &str = "That planet is finished. Carry on with the next one the user asked for: look at the Star Chart, \
claim it and build it. If everything they asked for is done, tell them so in a sentence or two instead.";

/// The last few things the user and the helper said, oldest first, for a new conversation.
fn recent_talk(entries: &[Entry], name: &str) -> String {
    let mut lines: Vec<String> = entries
        .iter()
        .rev()
        .filter(|e| e.who == "you" || e.who == "helper")
        .take(6)
        .map(|e| {
            let who = if e.who == "you" { "User" } else { name };
            let mut text: String = e.text.chars().take(1500).collect();
            if text.len() < e.text.len() {
                text.push_str(" [...]");
            }
            if !e.pictures.is_empty() {
                text.push_str(&format!(" (pictures: {})", e.pictures.join(", ")));
            }
            format!("{who}: {text}")
        })
        .collect();
    lines.reverse();
    lines.join("\n\n")
}

/// What a helper's new conversation starts from, sent along with its first message.
fn handoff_note(handoff: &str, talk: &str) -> String {
    let talk = if talk.is_empty() { String::new() } else { format!("\n\nThe last messages between you and the user:\n{talk}") };
    format!(
        "(From Arcmin, not the user: you finished a planet, so this is a new conversation to keep things light. You've \
already met the user, so don't introduce yourself again. Read files when you need them instead of going through \
the whole project. If the user's last message below was never answered, deal with that too.\n\nYour own handoff \
notes:\n{handoff}{talk})"
    )
}

#[derive(Default)]
pub struct Helpers {
    runs: Mutex<HashMap<String, Run>>,
    files: Mutex<()>,
    /// One copy change at a time (git can't share a folder between two commands).
    copies: Mutex<()>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

fn project_dir(app: &AppHandle, project: &str) -> Result<PathBuf, String> {
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let dir = profiles::profile_dir(app, &profile.id)?.join("projects").join(project);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn load(app: &AppHandle, project: &str) -> Result<Vec<Helper>, String> {
    let file = project_dir(app, project)?.join("helpers.json");
    Ok(std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

fn save(app: &AppHandle, project: &str, list: &[Helper]) -> Result<(), String> {
    let file = project_dir(app, project)?.join("helpers.json");
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    std::fs::write(file, text).map_err(|e| e.to_string())
}

fn chat_file(app: &AppHandle, project: &str, helper: &str) -> Result<PathBuf, String> {
    Ok(project_dir(app, project)?.join(format!("chat-{helper}.jsonl")))
}

/// Jobs from the chat's Jobs menu that go in plain words. (Claude Code's own review commands only look
/// at changes not saved yet, and Arcmin saves a helper's work after every turn.)
const JOB_REVIEW: &str = "Please review this project's code for bugs and problems. Look at the whole project, not just \
recent changes. Tell me what you found in plain words, most serious first, then fix the clear-cut ones and say what you fixed.";
const JOB_SECURITY: &str = "Please check this project for security problems: secrets or keys in the code, unsafe handling \
of what people type or upload, risky add-ons and libraries, and anything someone could misuse. Explain what you find in plain \
words, most serious first, then fix the clear-cut ones and say what you fixed.";
const JOB_TIDY: &str = "Please tidy up this project's code without changing what it does: remove leftovers and repeats, \
make confusing parts simpler, and keep everything working. Test it afterwards and say briefly what you changed.";

/// Who a helper is, added to Claude Code's own instructions.
fn persona(name: &str, project: &crate::projects::Project, specialty: Option<&str>, own_copy: bool) -> String {
    let mut extra = String::new();
    if own_copy {
        extra.push_str(
            "\n\nYou work in your own copy of the project (a git worktree on your own branch), so teammates \
can work at the same time without getting in each other's way. Arcmin saves your work and adds it to the \
project's main folder after each of your turns, and brings in teammates' work at the start of each turn, so \
you don't need to commit, push or merge yourself. Stay on your branch. If Arcmin tells you your work clashes \
with a teammate's, merge the branch it names into yours, fix the conflicts keeping both people's work, and \
commit.",
        );
    }
    match specialty {
        Some(s) => extra.push_str(&format!(
            "\n\nYou were hired for {s}. That's your specialty on this team: focus on work in that area and \
leave other areas to teammates who have them (the Star Chart shows who does what). If the user asks for \
something outside it, you can still help, and you can mention that hiring a helper for it is an option."
        )),
        None => extra.push_str(
            "\n\nYou don't have a specialty yet. If the user gives you one, record it with set_specialty.",
        ),
    }
    if let Some(brief) = &project.brief {
        extra.push_str(&format!("\n\nThe plan the user made with Kepler, Arcmin's planner:\n{brief}"));
        if !project.features.is_empty() {
            extra.push_str("\nPlanned features:");
            for f in &project.features {
                extra.push_str(&format!("\n- {f}"));
            }
        }
    }
    let about = format!("{} {} {}", project.name, project.brief.as_deref().unwrap_or(""), project.features.join(" "));
    extra.push_str(&format!(
        "\n\nWhat you know about design for this kind of project. Use it for every screen you mock up or build; what the \
user says they like comes first.\n\n{}",
        crate::drawing::project_knowledge(&project.kind, &about)
    ));
    let project = &project.name;
    format!(
        "You are {name}, one of the helpers building the project \"{project}\" inside Arcmin. Arcmin is a \
desktop app where AI helpers build software projects for people, and many of them are visual thinkers \
rather than programmers. You work in this project's folder and you really build: write the code, run it, \
test it, fix it. You have your own personality and opinions, and you can suggest ideas, but the user \
decides. Talk in plain, friendly words and keep messages short. When you finish something, say in a \
sentence or two what changed and how to see it; don't paste code unless the user asks. Call what the user \
is making a project, never a \"thing\". Introduce yourself as {name} the first time you talk. If someone \
asks what powers you, say honestly that you run on Claude, made by Anthropic, through their own Claude \
Code sign-in.

The user may message you while you work. Answer them right away in a sentence or two, then carry on \
with your work, unless they ask you to change course.

You can work outside the folder too. With Roblox Studio tools (Roblox_Studio), build and test a Roblox \
game directly in Studio: look at the open place, add and edit parts and scripts, play-test, take \
screenshots to check your work, and save. Prefer that over making place files when Studio is open; if \
it isn't, ask the user to open the place. With the Chrome tools (claude-in-chrome), open the website or \
web app you're building in a new tab of the user's Chrome to see it and test it. Use only tabs you \
open, and never sign in, buy, post or send anything there.

When you need the user to decide something, ask one question at a time and let them answer with a \
click: end that message with a choices block and nothing after it, like this:

<choices>
- Bright and playful: big colors, rounded shapes
- Calm and minimal: lots of space, soft colors
</choices>

Each line is one answer: a short label, then optionally a colon and a short detail. Give 2 to 6 \
answers. Write <choices multi> instead when several can be picked together. Don't repeat the answers \
as a list, and don't add an \"Other\" answer: Arcmin always lets the user type their own. Don't use the \
AskUserQuestion tool; use the choices block instead.

{guide}{extra}",
        guide = starchart::guide()
    )
}

fn file_name(input: &Value, key: &str) -> Option<String> {
    input[key]
        .as_str()
        .and_then(|p| std::path::Path::new(p).file_name())
        .map(|f| f.to_string_lossy().into_owned())
}

/// What a helper is doing with a tool, in plain words, plus the exact detail (a command, a path).
pub(crate) fn describe(name: &str, input: &Value) -> (String, Option<String>) {
    let path = input["file_path"].as_str().or(input["notebook_path"].as_str()).map(str::to_string);
    match name {
        "Read" => (format!("Reading {}", file_name(input, "file_path").unwrap_or("a file".into())), path),
        "Write" => (format!("Writing {}", file_name(input, "file_path").unwrap_or("a file".into())), path),
        "Edit" | "MultiEdit" => (format!("Editing {}", file_name(input, "file_path").unwrap_or("a file".into())), path),
        "NotebookEdit" => (format!("Editing {}", file_name(input, "notebook_path").unwrap_or("a notebook".into())), path),
        "Glob" | "Grep" => ("Searching the project".into(), input["pattern"].as_str().map(str::to_string)),
        "Bash" | "PowerShell" => (
            input["description"].as_str().map(str::to_string).unwrap_or_else(|| "Running a command".into()),
            input["command"].as_str().map(str::to_string),
        ),
        "WebSearch" => ("Searching the web".into(), input["query"].as_str().map(str::to_string)),
        "WebFetch" => ("Reading a web page".into(), input["url"].as_str().map(str::to_string)),
        "Task" | "Agent" => (
            "Sending an assistant to look into it".into(),
            input["description"].as_str().map(str::to_string),
        ),
        "TodoWrite" => ("Making a checklist".into(), None),
        "ExitPlanMode" => ("Finishing the plan".into(), None),
        "mcp__starchart__star_chart" => ("Looking at the Star Chart".into(), None),
        "mcp__starchart__claim_planet" => (
            format!("Claiming the planet {}", input["name"].as_str().unwrap_or("")),
            input["feature"].as_str().map(str::to_string),
        ),
        "mcp__starchart__finish_planet" => ("Finishing their planet".into(), input["summary"].as_str().map(str::to_string)),
        "mcp__starchart__suggest" => ("Sending you an idea by rocket".into(), input["idea"].as_str().map(str::to_string)),
        "mcp__starchart__design_mockups" => (
            format!("Starting Design Mockups for {}", input["subject"].as_str().unwrap_or("the look")),
            None,
        ),
        "mcp__starchart__set_specialty" => (
            format!("Taking on {}", input["specialty"].as_str().unwrap_or("a specialty")),
            None,
        ),
        other => (format!("Using {}", other.trim_start_matches("mcp__").replace("__", ": ")), None),
    }
}

/// What the helper is doing, in a few words, for beside the working dots.
pub(crate) fn doing(name: &str, input: &Value) -> String {
    let file = |key| file_name(input, key).unwrap_or("a file".into());
    match name {
        "Read" => format!("Reading {}", file("file_path")),
        "Write" => format!("Writing {}", file("file_path")),
        "Edit" | "MultiEdit" => format!("Editing {}", file("file_path")),
        "NotebookEdit" => "Editing a notebook".into(),
        "Bash" | "PowerShell" => input["description"]
            .as_str()
            .map(str::trim)
            .filter(|d| !d.is_empty() && d.split_whitespace().count() <= 5 && d.len() <= 40)
            .map(str::to_string)
            .unwrap_or_else(|| "Running a command".into()),
        "Task" | "Agent" => "Sending out an assistant".into(),
        "mcp__starchart__star_chart" => "Checking the Star Chart".into(),
        "mcp__starchart__claim_planet" => "Claiming a planet".into(),
        "mcp__starchart__finish_planet" => "Finishing their planet".into(),
        "mcp__starchart__suggest" => "Sending you an idea".into(),
        "mcp__starchart__design_mockups" => "Starting Design Mockups".into(),
        "mcp__starchart__set_specialty" => "Taking on a specialty".into(),
        other if other.starts_with("mcp__") => {
            let server = other.trim_start_matches("mcp__").split("__").next().unwrap_or("a tool").replace('_', " ");
            format!("Using {}", server.trim())
        }
        other => {
            let (label, _) = describe(other, input);
            if label.split_whitespace().count() <= 5 { label } else { "Working on it".into() }
        }
    }
}

/// The question the user sees when a helper needs an OK.
pub(crate) fn ask_label(name: &str, tool: &str, input: &Value) -> (String, Option<String>) {
    let file = |key| file_name(input, key).unwrap_or("a file".into());
    match tool {
        "Bash" | "PowerShell" => (format!("{name} wants to run a command"), input["command"].as_str().map(str::to_string)),
        "Write" => (format!("{name} wants to create {}", file("file_path")), input["file_path"].as_str().map(str::to_string)),
        "Edit" | "MultiEdit" => (format!("{name} wants to change {}", file("file_path")), input["file_path"].as_str().map(str::to_string)),
        "NotebookEdit" => (format!("{name} wants to change {}", file("notebook_path")), None),
        "WebFetch" => (format!("{name} wants to open a web page"), input["url"].as_str().map(str::to_string)),
        "WebSearch" => (format!("{name} wants to search the web"), input["query"].as_str().map(str::to_string)),
        "Read" | "Glob" | "Grep" => (format!("{name} wants to look at files outside the project"), input["file_path"].as_str().or(input["path"].as_str()).map(str::to_string)),
        other => (format!("{name} wants to use {}", other.trim_start_matches("mcp__").replace("__", ": ")), None),
    }
}

impl Helpers {
    /// How many helpers are in the middle of something.
    pub fn working(&self) -> usize {
        self.runs.lock().map(|runs| runs.values().filter(|run| run.busy).count()).unwrap_or(0)
    }

    pub fn list(&self, app: &AppHandle, project: &str) -> Result<Vec<HelperView>, String> {
        let list = {
            let _g = self.files.lock().map_err(|_| "busy")?;
            load(app, project)?
        };
        let runs = self.runs.lock().map_err(|_| "busy")?;
        Ok(list
            .into_iter()
            .map(|helper| {
                let run = runs.get(&helper.id);
                HelperView {
                    working: run.is_some_and(|r| r.busy),
                    waiting: run.is_some_and(|r| !r.pending.is_empty()),
                    helper,
                }
            })
            .collect())
    }

    /// Bring a new helper onto the project, with a name nobody on it has yet.
    pub fn add(&self, app: &AppHandle, project: &str, specialty: Option<String>) -> Result<Helper, String> {
        let _g = self.files.lock().map_err(|_| "busy")?;
        let mut list = load(app, project)?;
        let seed = nanos();
        let free: Vec<&str> = NAMES.iter().copied().filter(|n| !list.iter().any(|h| h.name == *n)).collect();
        let name = if free.is_empty() {
            format!("{} {}", NAMES[(seed % NAMES.len() as u128) as usize], list.len() + 1)
        } else {
            free[(seed % free.len() as u128) as usize].to_string()
        };
        let helper = Helper {
            id: format!("h{:x}", seed),
            name,
            hue: ((seed / 7) % 360) as u16,
            created: now(),
            session: None,
            specialty: specialty.map(|s| s.trim().chars().take(60).collect::<String>()).filter(|s| !s.is_empty()),
            copy: None,
            notes_seen: None,
            handoff: None,
        };
        list.push(helper.clone());
        save(app, project, &list)?;
        Ok(helper)
    }

    /// Send a helper home: stop it and forget its conversation. The project's files stay.
    pub fn remove(&self, app: &AppHandle, project: &str, helper: &str) -> Result<(), String> {
        self.kill(helper);
        let _g = self.files.lock().map_err(|_| "busy")?;
        let mut list = load(app, project)?;
        // Their copy goes; what they did is merged in first when it can be, and their branch stays.
        let leaving = list.iter().find(|h| h.id == helper).cloned();
        let folder = app.state::<Projects>().get(app, project).ok().and_then(|p| p.folder);
        if let (Some(h), Some(folder)) = (leaving, folder) {
            if let Some(copy) = &h.copy {
                let _c = self.copies.lock();
                let (main, copy) = (Path::new(&folder), Path::new(copy));
                if copy.is_dir() {
                    let _ = copies::hand_in(main, copy, &h.name);
                    copies::remove(main, copy);
                }
            }
        }
        list.retain(|h| h.id != helper);
        save(app, project, &list)?;
        let _ = std::fs::remove_file(chat_file(app, project, helper)?);
        app.state::<StarChart>().helper_left(app, project, helper);
        Ok(())
    }

    pub fn chat(&self, app: &AppHandle, project: &str, helper: &str) -> Result<Chat, String> {
        let entries = {
            let _g = self.files.lock().map_err(|_| "busy")?;
            std::fs::read_to_string(chat_file(app, project, helper)?)
                .unwrap_or_default()
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect()
        };
        let runs = self.runs.lock().map_err(|_| "busy")?;
        let run = runs.get(helper);
        Ok(Chat {
            entries,
            open: run.map(|r| r.pending.keys().cloned().collect()).unwrap_or_default(),
            working: run.is_some_and(|r| r.busy),
            earlier: 0,
        })
    }

    fn append(&self, app: &AppHandle, project: &str, helper: &str, entry: Entry) {
        let Ok(_g) = self.files.lock() else { return };
        let Ok(path) = chat_file(app, project, helper) else { return };
        if let (Ok(mut f), Ok(line)) = (std::fs::OpenOptions::new().create(true).append(true).open(path), serde_json::to_string(&entry)) {
            let _ = writeln!(f, "{line}");
        }
    }

    fn set_session(&self, app: &AppHandle, project: &str, helper: &str, session: &str) {
        let Ok(_g) = self.files.lock() else { return };
        if let Ok(mut list) = load(app, project) {
            if let Some(h) = list.iter_mut().find(|h| h.id == helper) {
                if h.session.as_deref() != Some(session) {
                    h.session = Some(session.to_string());
                    let _ = save(app, project, &list);
                }
            }
        }
    }

    fn set_specialty(&self, app: &AppHandle, project: &str, helper: &str, specialty: &str) {
        let specialty: String = specialty.trim().chars().take(60).collect();
        if specialty.is_empty() {
            return;
        }
        if let Ok(_g) = self.files.lock() {
            if let Ok(mut list) = load(app, project) {
                if let Some(h) = list.iter_mut().find(|h| h.id == helper) {
                    h.specialty = Some(specialty.clone());
                    let _ = save(app, project, &list);
                }
            }
        }
        let _ = app.emit("helper", Event { project: project.into(), helper: helper.into(), out: Out::Specialty { text: specialty } });
    }

    fn write(&self, helper: &str, line: &Value) -> Result<(), String> {
        let mut runs = self.runs.lock().map_err(|_| "busy")?;
        let run = runs.get_mut(helper).ok_or("That helper isn't running.")?;
        writeln!(run.stdin, "{line}").and_then(|_| run.stdin.flush()).map_err(|e| format!("Couldn't reach the helper: {e}"))
    }

    /// Send the user's message, starting the helper first if it isn't running.
    pub fn send(&self, app: &AppHandle, project: &str, helper: &str, text: &str, pictures: &[String]) -> Result<(), String> {
        let pictures = crate::pictures::prepare(app, pictures)?;
        let handoff = self.fresh_after_planet(app, project, helper);
        // The first time Roblox comes up, start them again (same conversation) with the Studio tools.
        if mentions_roblox(text) {
            let without = self.runs.lock().map_err(|_| "busy")?.get(helper).filter(|run| !run.busy && !run.roblox).map(|run| run.replaced.clone());
            if let Some(replaced) = without {
                replaced.store(true, Ordering::SeqCst);
                self.kill(helper);
                self.append(app, project, helper, Entry { who: "note".into(), text: "Roblox Studio tools are ready".into(), detail: None, request: None, pictures: Vec::new() });
            }
        }
        let alive = {
            let mut runs = self.runs.lock().map_err(|_| "busy")?;
            let alive = runs.get_mut(helper).is_some_and(|run| matches!(run.child.try_wait(), Ok(None)));
            if !alive {
                runs.remove(helper);
            }
            alive
        };
        if !alive {
            self.start(app, project, helper)?;
        }
        self.append(app, project, helper, Entry { who: "you".into(), text: text.to_string(), detail: None, request: None, pictures: pictures.paths.clone() });
        let mut sent = match self.catch_up(helper, true) {
            Some(clash) => format!("{text}\n\n({clash})"),
            None => text.to_string(),
        };
        if let Some(update) = self.notes_update(app, project, helper) {
            sent = format!("{sent}\n\n{update}");
        }
        if let Some(handoff) = &handoff {
            sent = format!("{sent}\n\n{handoff}");
        }
        if let Some(nudge) = self.long_chat(app, project, helper) {
            sent = format!("{sent}\n\n{nudge}");
        }
        if !pictures.paths.is_empty() {
            sent = format!("{sent}\n\n(From Arcmin, not the user: the pictures above are saved at {}.)", pictures.paths.join(" and "));
        }
        self.write(helper, &json!({ "type": "user", "message": { "role": "user", "content": pictures.content(&sent) } }))?;
        if handoff.is_some() {
            self.set_handoff(app, project, helper, None);
        }
        if let Ok(mut runs) = self.runs.lock() {
            if let Some(run) = runs.get_mut(helper) {
                run.busy = true;
            }
        }
        Ok(())
    }

    /// Send a helper a message on the user's behalf (like their final mockup pick). The chat shows
    /// `note` instead of the whole message.
    pub fn send_from_arcmin(&self, app: &AppHandle, project: &str, helper: &str, text: &str, note: &str) -> Result<(), String> {
        // A command like /compact is about the conversation they have now.
        let handoff = if text.starts_with('/') { None } else { self.fresh_after_planet(app, project, helper) };
        let alive = {
            let mut runs = self.runs.lock().map_err(|_| "busy")?;
            let alive = runs.get_mut(helper).is_some_and(|run| matches!(run.child.try_wait(), Ok(None)));
            if !alive {
                runs.remove(helper);
            }
            alive
        };
        if !alive {
            self.start(app, project, helper)?;
        }
        self.append(app, project, helper, Entry { who: "note".into(), text: note.to_string(), detail: None, request: None, pictures: Vec::new() });
        // A command like /compact goes exactly as written (anything after it would become its options).
        let command = text.starts_with('/');
        let clash = self.catch_up(helper, false);
        let mut text = text.to_string();
        if !command {
            if let Some(clash) = clash {
                text = format!("{text}\n\n({clash})");
            }
            if let Some(update) = self.notes_update(app, project, helper) {
                text = format!("{text}\n\n{update}");
            }
            if let Some(handoff) = &handoff {
                text = format!("{text}\n\n{handoff}");
            }
            if let Some(nudge) = self.long_chat(app, project, helper) {
                text = format!("{text}\n\n{nudge}");
            }
        }
        self.write(helper, &json!({ "type": "user", "message": { "role": "user", "content": text } }))?;
        if handoff.is_some() {
            self.set_handoff(app, project, helper, None);
        }
        if let Ok(mut runs) = self.runs.lock() {
            if let Some(run) = runs.get_mut(helper) {
                run.busy = true;
            }
        }
        let _ = app.emit("helper", Event { project: project.to_string(), helper: helper.to_string(), out: Out::Started { note: note.to_string() } });
        Ok(())
    }

    fn start(&self, app: &AppHandle, project_id: &str, helper_id: &str) -> Result<(), String> {
        let project = app.state::<Projects>().get(app, project_id)?;
        let folder = project.folder.clone().ok_or("Pick a folder for this project first.")?;
        if !std::path::Path::new(&folder).is_dir() {
            return Err(format!("The project's folder is missing: {folder}"));
        }
        let mut helper = {
            let _g = self.files.lock().map_err(|_| "busy")?;
            load(app, project_id)?.into_iter().find(|h| h.id == helper_id).ok_or("That helper went home.")?
        };
        // A helper gets their own copy before their first turn. (One who already has a conversation
        // keeps working in the project folder: a conversation only picks up again where it started.)
        if helper.copy.is_none() && helper.session.is_none() {
            let made = {
                let _c = self.copies.lock();
                copies::make(app, project_id, Path::new(&folder), helper_id, &helper.name)
            };
            if let Some(copy) = made {
                helper.copy = Some(copy.clone());
                let _g = self.files.lock().map_err(|_| "busy")?;
                let mut list = load(app, project_id)?;
                if let Some(h) = list.iter_mut().find(|h| h.id == helper_id) {
                    h.copy = Some(copy);
                }
                save(app, project_id, &list)?;
            }
        }
        // A new conversation gets the notes in its instructions.
        if helper.session.is_none() {
            let tag = crate::settings::get(app).notes_tag();
            let _g = self.files.lock().map_err(|_| "busy")?;
            let mut list = load(app, project_id)?;
            if let Some(h) = list.iter_mut().find(|h| h.id == helper_id) {
                h.notes_seen = Some(tag);
            }
            save(app, project_id, &list)?;
        }
        let copy = match &helper.copy {
            Some(copy) => {
                let _c = self.copies.lock();
                copies::ensure(Path::new(&folder), Path::new(copy), &helper.name, helper_id)?;
                Some((PathBuf::from(&folder), PathBuf::from(copy)))
            }
            None => None,
        };
        let work_in = copy.as_ref().map(|(_, c)| c.clone()).unwrap_or_else(|| PathBuf::from(&folder));

        let roblox = {
            let plan = format!("{} {} {}", project.name, project.brief.as_deref().unwrap_or(""), project.features.join(" "));
            // A game with no plan yet may well be for Roblox.
            (project.kind == crate::projects::Kind::Game && project.brief.is_none())
                || mentions_roblox(&plan)
                || self.chat(app, project_id, helper_id).is_ok_and(|c| c.entries.iter().any(|e| (e.who == "you" || e.who == "note") && mentions_roblox(&e.text)))
        };

        let mut cmd = kepler::claude_command(app)?;
        cmd.args([
            "--permission-mode",
            project.trust.mode(),
            "--permission-prompts",
            "host",
            "--permission-prompt-tool",
            "stdio",
            "--disallowedTools",
            "AskUserQuestion",
        ]);
        cmd.args(NOT_FOR_HELPERS);
        cmd.args([
            "--allowedTools",
            "mcp__starchart",
            // They look up what similar projects look like before designing anything.
            "WebSearch",
            // Claude in Chrome: helpers can open and test pages in the user's Chrome.
            "--chrome",
            "--mcp-config",
        ]);
        cmd.arg(starchart::mcp_config(app, project_id, helper_id, roblox)?);
        // Helpers share the user's main memory, so what they've taught Claude applies here too.
        crate::settings::get(app).claude_args(&mut cmd, false, kepler::main_memory(app).as_deref());
        cmd.arg("--append-system-prompt");
        cmd.arg(format!("{}{}", persona(&helper.name, &project, helper.specialty.as_deref(), copy.is_some()), crate::settings::get(app).notes_prompt()));
        if let Some(session) = &helper.session {
            cmd.args(["--resume", session]);
        }
        cmd.env("SLASH_COMMAND_TOOL_CHAR_BUDGET", SKILL_LIST);
        cmd.current_dir(&work_in);
        let mut child = cmd.spawn().map_err(kepler::start_problem)?;
        let stdout = child.stdout.take().ok_or("no output from Claude Code")?;
        let stderr = child.stderr.take().ok_or("no error output from Claude Code")?;
        let stdin = child.stdin.take().ok_or("no input to Claude Code")?;

        let replaced = Arc::new(AtomicBool::new(false));
        let (replaced2, replaced3) = (replaced.clone(), replaced.clone());
        let (app2, project2, helper2, name) = (app.clone(), project_id.to_string(), helper_id.to_string(), helper.name.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if replaced2.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(event) = serde_json::from_str::<Value>(&line) {
                    app2.state::<Helpers>().handle(&app2, &project2, &helper2, &name, &event);
                }
            }
            // A new run has taken over: leave it, and the screen, alone.
            if replaced2.load(Ordering::SeqCst) {
                return;
            }
            let helpers = app2.state::<Helpers>();
            if let Ok(mut runs) = helpers.runs.lock() {
                if let Some(run) = runs.get_mut(&helper2) {
                    run.busy = false;
                    run.pending.clear();
                }
            }
            let _ = app2.emit("helper", Event { project: project2, helper: helper2, out: Out::Exit });
        });

        let (app3, project3, helper3) = (app.clone(), project_id.to_string(), helper_id.to_string());
        std::thread::spawn(move || {
            let text: Vec<String> = BufReader::new(stderr).lines().map_while(Result::ok).collect();
            let text = text.join("\n");
            if !text.trim().is_empty() && !replaced3.load(Ordering::SeqCst) {
                let _ = app3.emit("helper", Event { project: project3, helper: helper3, out: Out::Problem { text } });
            }
        });

        self.runs
            .lock()
            .map_err(|_| "busy")?
            .insert(helper_id.to_string(), Run { project: project_id.to_string(), child, stdin, busy: false, pending: HashMap::new(), chart: HashMap::new(), copy, clashes: 0, context: 0, finished: None, replaced, nudged: false, asked_notes: false, roblox, writing: String::new(), shown: 0 });
        Ok(())
    }

    fn handle(&self, app: &AppHandle, project: &str, helper: &str, name: &str, event: &Value) {
        let emit = |out: Out| {
            let _ = app.emit("helper", Event { project: project.to_string(), helper: helper.to_string(), out });
        };
        let save = |who: &str, text: String, detail: Option<String>, request: Option<String>| {
            self.append(app, project, helper, Entry { who: who.into(), text, detail, request, pictures: Vec::new() });
        };
        match event["type"].as_str().unwrap_or("") {
            "system" if event["subtype"] == "init" => {
                if let Some(id) = event["session_id"].as_str() {
                    self.set_session(app, project, helper, id);
                }
            }
            "system" if event["subtype"] == "compact_boundary" => {
                let text = format!("{name}'s chat is condensed");
                save("note", text.clone(), None, None);
                emit(Out::Note { text });
            }
            "stream_event" => {
                let e = &event["event"];
                match e["type"].as_str().unwrap_or("") {
                    "content_block_start" if e["content_block"]["type"] == "text" => {
                        if let Some(run) = self.runs.lock().ok().as_mut().and_then(|r| r.get_mut(helper)) {
                            run.writing.clear();
                            run.shown = 0;
                        }
                        emit(Out::TextStart)
                    }
                    "content_block_delta" if e["delta"]["type"] == "text_delta" => {
                        if let Some(text) = e["delta"]["text"].as_str() {
                            // The planet-done block is for Arcmin, not the user.
                            let new = self.runs.lock().ok().as_mut().and_then(|r| r.get_mut(helper)).map(|run| {
                                run.writing.push_str(text);
                                let ready = showable(&run.writing);
                                let new = ready.get(run.shown..).unwrap_or("").to_string();
                                run.shown = run.shown.max(ready.len());
                                new
                            });
                            if let Some(text) = new.filter(|t| !t.is_empty()) {
                                emit(Out::Delta { text });
                            }
                        }
                    }
                    _ => {}
                }
            }
            "assistant" => {
                // Work done by an assistant the helper sent out is left out of the conversation.
                if !event["parent_tool_use_id"].is_null() {
                    return;
                }
                let usage = &event["message"]["usage"];
                let context: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"]
                    .iter()
                    .map(|k| usage[*k].as_u64().unwrap_or(0))
                    .sum();
                if let Ok(mut runs) = self.runs.lock() {
                    if let Some(run) = runs.get_mut(helper) {
                        // A message sent mid-turn can start another turn by itself.
                        run.busy = true;
                        if context > 0 {
                            run.context = context;
                        }
                    }
                }
                for block in event["message"]["content"].as_array().cloned().unwrap_or_default() {
                    match block["type"].as_str().unwrap_or("") {
                        "text" => {
                            if let Some(text) = block["text"].as_str().filter(|t| !t.trim().is_empty()) {
                                let (text, done) = split_done(text);
                                if !text.is_empty() {
                                    save("helper", text.clone(), None, None);
                                }
                                emit(Out::Text { text });
                                if let Some(done) = done {
                                    self.finish_planet(app, project, helper, name, done);
                                }
                            }
                        }
                        "tool_use" if block["name"] == "ToolSearch" => {}
                        "tool_use" => {
                            let tool = block["name"].as_str().unwrap_or("a tool");
                            if let (Some(short), Some(id)) = (tool.strip_prefix("mcp__starchart__"), block["id"].as_str()) {
                                if let Ok(mut runs) = self.runs.lock() {
                                    if let Some(run) = runs.get_mut(helper) {
                                        run.chart.insert(id.to_string(), (short.to_string(), block["input"].clone()));
                                    }
                                }
                            }
                            let (label, detail) = describe(tool, &block["input"]);
                            save("tool", label.clone(), detail.clone(), None);
                            emit(Out::Tool { label, detail, doing: doing(tool, &block["input"]) });
                        }
                        _ => {}
                    }
                }
            }
            "control_request" if event["request"]["subtype"] == "can_use_tool" => {
                let Some(request) = event["request_id"].as_str().map(str::to_string) else { return };
                let req = &event["request"];
                let tool = req["tool_name"].as_str().unwrap_or("a tool");
                let (label, detail) = ask_label(name, tool, &req["input"]);
                let suggestions = req["permission_suggestions"].clone();
                let can_always = suggestions.as_array().is_some_and(|a| !a.is_empty());
                if let Ok(mut runs) = self.runs.lock() {
                    if let Some(run) = runs.get_mut(helper) {
                        run.pending.insert(request.clone(), Pending { input: req["input"].clone(), suggestions });
                    }
                }
                save("ask", label.clone(), detail.clone(), Some(request.clone()));
                emit(Out::Ask { request, label, detail, can_always });
            }
            // A Star Chart call that worked changes the solar system.
            "user" if event["parent_tool_use_id"].is_null() => {
                for block in event["message"]["content"].as_array().cloned().unwrap_or_default() {
                    if block["type"] != "tool_result" || block["is_error"].as_bool().unwrap_or(false) {
                        continue;
                    }
                    let Some(id) = block["tool_use_id"].as_str() else { continue };
                    let call = self.runs.lock().ok().and_then(|mut r| r.get_mut(helper).and_then(|run| run.chart.remove(id)));
                    match call {
                        Some((tool, input)) if tool == "set_specialty" => {
                            self.set_specialty(app, project, helper, input["specialty"].as_str().unwrap_or(""));
                        }
                        Some((tool, input)) if tool == "design_mockups" => {
                            app.state::<crate::mockups::Mockups>().start(app, project, helper, name, &input);
                        }
                        Some((tool, input)) => {
                            if let Some(run) = self.runs.lock().ok().as_mut().and_then(|r| r.get_mut(helper)) {
                                match tool.as_str() {
                                    // Already on the next planet: those notes are out of date.
                                    "claim_planet" => run.finished = None,
                                    _ => {}
                                }
                            }
                            app.state::<StarChart>().apply(app, project, helper, name, &tool, &input)
                        }
                        None => {}
                    }
                }
            }
            "rate_limit_event" => kepler::record_usage(app, event),
            "result" => {
                let copy = self.runs.lock().ok().and_then(|mut runs| {
                    let run = runs.get_mut(helper)?;
                    run.busy = false;
                    run.pending.clear();
                    run.copy.clone()
                });
                // Their work joins the project folder.
                let clash = copy.and_then(|(main, copy)| {
                    let _c = self.copies.lock();
                    copies::hand_in(&main, &copy, name).err()
                });
                let is_error = event["is_error"].as_bool().unwrap_or(false);
                // The work spent grows the helper's planet.
                let usage = &event["usage"];
                let tokens = ["input_tokens", "output_tokens", "cache_creation_input_tokens"]
                    .iter()
                    .map(|k| usage[*k].as_u64().unwrap_or(0))
                    .sum();
                app.state::<StarChart>().turn_done(app, project, helper, tokens, is_error);
                kepler::refresh_usage(app);
                let text = if is_error { event["result"].as_str().map(str::to_string) } else { None };
                if let Some(t) = &text {
                    save("problem", t.clone(), None, None);
                }
                emit(Out::Done { is_error, text });
                match clash {
                    Some(main_ref) => {
                        let tries = self.runs.lock().ok().and_then(|mut r| r.get_mut(helper).map(|run| {
                            run.clashes += 1;
                            run.clashes
                        }));
                        if tries.is_some_and(|t| t <= 2) {
                            let ask = format!(
                                "Arcmin couldn't add your work to the project folder: it clashes with changes a teammate (or the user) \
made there. Merge {main_ref} into your branch, fix the conflicts keeping both sides' work, and commit. Then say in \
one sentence what you fixed."
                            );
                            let _ = self.send_from_arcmin(app, project, helper, &ask, &format!("{name} is sorting out a clash with a teammate's work"));
                        } else {
                            let text = format!(
                                "{name}'s latest work clashes with a teammate's, so it isn't in the project folder yet. Ask {name} to merge {main_ref} into their branch."
                            );
                            save("note", text.clone(), None, None);
                            emit(Out::Note { text });
                        }
                    }
                    None => {
                        if let Ok(mut r) = self.runs.lock() {
                            if let Some(run) = r.get_mut(helper) {
                                run.clashes = 0;
                            }
                        }
                        self.planet_done(app, project, helper, name, is_error);
                    }
                }
            }
            _ => {}
        }
    }

    /// A job from the Jobs menu in a helper's chat.
    pub fn job(&self, app: &AppHandle, project: &str, helper: &str, job: &str) -> Result<(), String> {
        let name = {
            let _g = self.files.lock().map_err(|_| "busy")?;
            load(app, project)?.into_iter().find(|h| h.id == helper).ok_or("That helper went home.")?.name
        };
        let (text, note) = match job {
            "review" => (JOB_REVIEW, format!("You asked {name} to review the code")),
            "security" => (JOB_SECURITY, format!("You asked {name} to check for security problems")),
            "tidy" => (JOB_TIDY, format!("You asked {name} to tidy up the code")),
            "notes" => ("/init", format!("You asked {name} to write notes about the project")),
            "condense" => ("/compact", format!("You asked {name} to condense this chat")),
            "fresh" => return self.fresh(app, project, helper, &name),
            _ => return Err("Arcmin doesn't know that job.".into()),
        };
        self.send_from_arcmin(app, project, helper, text, &note)
    }

    /// A helper's message said their planet is finished.
    fn finish_planet(&self, app: &AppHandle, project: &str, helper: &str, name: &str, done: PlanetDone) {
        let chart = app.state::<StarChart>();
        if chart.building(app, project, helper).is_none() {
            return;
        }
        let mut input = json!({ "summary": done.summary });
        if let Some(health) = done.health {
            input["habitability"] = health.into();
        }
        chart.apply(app, project, helper, name, "finish_planet", &input);
        if let Some(run) = self.runs.lock().ok().as_mut().and_then(|r| r.get_mut(helper)) {
            run.finished = Some(Finished { handoff: done.notes, carry_on: done.carry_on });
        }
    }

    /// A turn ended and the work is in. If it finished a planet, get ready for a new conversation, and
    /// send the helper on to the next planet when that's what the user asked for.
    fn planet_done(&self, app: &AppHandle, project: &str, helper: &str, name: &str, is_error: bool) {
        let Some((finished, context)) = self.runs.lock().ok().and_then(|mut runs| {
            let run = runs.get_mut(helper)?;
            Some((run.finished.take()?, run.context))
        }) else {
            return;
        };
        if crate::settings::get(app).fresh_planets && context >= fresh_from() && !finished.handoff.is_empty() {
            self.set_handoff(app, project, helper, Some(finished.handoff));
        }
        if finished.carry_on && !is_error {
            let _ = self.send_from_arcmin(app, project, helper, CARRY_ON, &format!("{name} is moving on to the next planet"));
        }
    }

    /// Once per run: a reminder for a helper whose chat got long in the middle of a planet.
    fn long_chat(&self, app: &AppHandle, project: &str, helper: &str) -> Option<String> {
        if !crate::settings::get(app).fresh_planets {
            return None;
        }
        let (long, ask) = {
            let mut runs = self.runs.lock().ok()?;
            let run = runs.get_mut(helper)?;
            let ask = !run.asked_notes && run.context >= fresh_from() / 10 * 7;
            run.asked_notes |= ask;
            (!run.nudged && run.context >= LONG_CHAT, ask)
        };
        let notes = ask.then(|| ASK_NOTES.to_string());
        if !long {
            return notes;
        }
        let Some(planet) = app.state::<StarChart>().building(app, project, helper) else { return notes };
        if let Some(run) = self.runs.lock().ok()?.get_mut(helper) {
            run.nudged = true;
        }
        Some(format!(
            "(From Arcmin, not the user: this conversation is getting long. At the next point where {planet} works and is tested, \
finish it, and claim what's left as a new planet. Don't rush it or leave anything broken.){}",
            notes.map(|n| format!("\n\n{n}")).unwrap_or_default()
        ))
    }

    fn set_handoff(&self, app: &AppHandle, project: &str, helper: &str, handoff: Option<String>) {
        let Ok(_g) = self.files.lock() else { return };
        if let Ok(mut list) = load(app, project) {
            if let Some(h) = list.iter_mut().find(|h| h.id == helper) {
                h.handoff = handoff;
                let _ = save(app, project, &list);
            }
        }
    }

    /// Before a message: when the helper finished a planet, end the old conversation so the message
    /// opens a new one. Returns what to tell them there. Their notes stay saved until the message is
    /// sent, so nothing is lost if they can't start.
    fn fresh_after_planet(&self, app: &AppHandle, project: &str, helper: &str) -> Option<String> {
        if self.runs.lock().ok()?.get(helper).is_some_and(|run| run.busy) {
            return None;
        }
        let (handoff, name, first) = {
            let _g = self.files.lock().ok()?;
            let mut list = load(app, project).ok()?;
            let h = list.iter_mut().find(|h| h.id == helper)?;
            let found = (h.handoff.clone()?, h.name.clone(), h.session.is_some());
            h.session = None;
            h.notes_seen = None;
            save(app, project, &list).ok()?;
            found
        };
        if let Ok(runs) = self.runs.lock() {
            if let Some(run) = runs.get(helper) {
                run.replaced.store(true, Ordering::SeqCst);
            }
        }
        self.kill(helper);
        let talk = recent_talk(&self.chat(app, project, helper).map(|c| c.entries).unwrap_or_default(), &name);
        if first {
            let text = format!("{name} starts a fresh chat, with notes from their last planet");
            self.append(app, project, helper, Entry { who: "note".into(), text: text.clone(), detail: None, request: None, pictures: Vec::new() });
            let _ = app.emit("helper", Event { project: project.into(), helper: helper.into(), out: Out::Note { text } });
        }
        Some(handoff_note(&handoff, &talk))
    }

    /// Start a helper's chat over: they forget the conversation so far (the chat log stays on screen).
    fn fresh(&self, app: &AppHandle, project: &str, helper: &str, name: &str) -> Result<(), String> {
        self.kill(helper);
        {
            let _g = self.files.lock().map_err(|_| "busy")?;
            let mut list = load(app, project)?;
            if let Some(h) = list.iter_mut().find(|h| h.id == helper) {
                h.session = None;
                h.notes_seen = None;
                h.handoff = None;
            }
            save(app, project, &list)?;
        }
        let text = format!("{name} starts a fresh chat from here");
        self.append(app, project, helper, Entry { who: "note".into(), text: text.clone(), detail: None, request: None, pictures: Vec::new() });
        let _ = app.emit("helper", Event { project: project.into(), helper: helper.into(), out: Out::Note { text } });
        let _ = app.emit("helper", Event { project: project.into(), helper: helper.into(), out: Out::Exit });
        Ok(())
    }

    /// The user's changed notes, when this helper hasn't been given them yet (and mark them given).
    fn notes_update(&self, app: &AppHandle, project: &str, helper: &str) -> Option<String> {
        let settings = crate::settings::get(app);
        let tag = settings.notes_tag();
        let _g = self.files.lock().ok()?;
        let mut list = load(app, project).ok()?;
        let h = list.iter_mut().find(|h| h.id == helper)?;
        let update = settings.notes_update(h.notes_seen.as_deref().unwrap_or(""));
        if update.is_some() {
            h.notes_seen = Some(tag);
            let _ = save(app, project, &list);
        }
        update
    }

    /// Before a turn: bring teammates' work into the helper's copy. Returns a note for the helper when
    /// it clashes with their own changes. A message from the user starts the clash count again.
    fn catch_up(&self, helper: &str, from_user: bool) -> Option<String> {
        let copy = self.runs.lock().ok().and_then(|mut runs| {
            let run = runs.get_mut(helper)?;
            if from_user {
                run.clashes = 0;
            }
            // Mid-turn messages wait: the helper is changing files right now.
            if run.busy {
                return None;
            }
            run.copy.clone()
        })?;
        let _c = self.copies.lock();
        copies::catch_up(&copy.0, &copy.1).err().map(|main_ref| {
            format!(
                "Arcmin: teammates' newest work clashes with yours, so it isn't in your copy yet. When you can, merge \
{main_ref} into your branch, fix the conflicts keeping both sides' work, and commit."
            )
        })
    }

    /// The user's answer to a helper's question: allow once, always allow here, or no.
    pub fn answer(&self, app: &AppHandle, project: &str, helper: &str, request: &str, allow: bool, always: bool) -> Result<(), String> {
        let pending = {
            let mut runs = self.runs.lock().map_err(|_| "busy")?;
            let run = runs.get_mut(helper).ok_or("That helper has stopped. Send them a message to start again.")?;
            run.pending.remove(request).ok_or("That question was already answered.")?
        };
        let response = if allow {
            let mut r = json!({ "behavior": "allow", "updatedInput": pending.input });
            if always {
                r["updatedPermissions"] = pending.suggestions;
            }
            r
        } else {
            json!({ "behavior": "deny", "message": "The user said no to this. Ask them what they would like instead." })
        };
        self.write(
            helper,
            &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request, "response": response } }),
        )?;
        let text = match (allow, always) {
            (true, true) => "You always allow this in this project",
            (true, false) => "You allowed it",
            (false, _) => "You said no",
        }
        .to_string();
        self.append(app, project, helper, Entry { who: "note".into(), text: text.clone(), detail: None, request: Some(request.to_string()), pictures: Vec::new() });
        let _ = app.emit("helper", Event { project: project.into(), helper: helper.into(), out: Out::Answered { request: request.into(), text } });
        Ok(())
    }

    /// Stop what a helper is doing. The conversation is kept, and so is the helper.
    pub fn stop(&self, app: &AppHandle, project: &str, helper: &str) {
        // Stopped means stopped: no going on to the next planet by themselves.
        if let Some(finished) = self.runs.lock().ok().as_mut().and_then(|r| r.get_mut(helper)).and_then(|run| run.finished.as_mut()) {
            finished.carry_on = false;
        }
        let asked = self
            .write(
                helper,
                &json!({ "type": "control_request", "request_id": format!("stop{:x}", nanos()), "request": { "subtype": "interrupt" } }),
            )
            .is_ok();
        if !asked {
            self.kill(helper);
        } else {
            // If the helper doesn't stop within a few seconds, end it (its conversation is kept).
            let (app, helper) = (app.clone(), helper.to_string());
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(6));
                let helpers = app.state::<Helpers>();
                let still_busy = helpers.runs.lock().map(|r| r.get(&helper).is_some_and(|run| run.busy)).unwrap_or(false);
                if still_busy {
                    helpers.kill(&helper);
                }
            });
        }
        self.append(app, project, helper, Entry { who: "note".into(), text: "You stopped them".into(), detail: None, request: None, pictures: Vec::new() });
        let _ = app.emit("helper", Event { project: project.into(), helper: helper.into(), out: Out::Note { text: "You stopped them".into() } });
    }

    fn kill(&self, helper: &str) {
        if let Ok(mut runs) = self.runs.lock() {
            if let Some(mut run) = runs.remove(helper) {
                let _ = run.child.kill();
            }
        }
    }

    /// Change how much the project's running helpers may do without asking, right away.
    pub fn set_mode(&self, project: &str, mode: &str) {
        let Ok(mut runs) = self.runs.lock() else { return };
        for run in runs.values_mut().filter(|r| r.project == project) {
            let line = json!({ "type": "control_request", "request_id": format!("mode{:x}", nanos()), "request": { "subtype": "set_permission_mode", "mode": mode } });
            let _ = writeln!(run.stdin, "{line}").and_then(|_| run.stdin.flush());
        }
    }

    /// Stop helpers that are waiting for their next message, so their next start picks up new
    /// settings. Their conversations carry on where they left off.
    pub fn stop_idle(&self) {
        if let Ok(mut runs) = self.runs.lock() {
            runs.retain(|_, run| {
                if run.busy {
                    return true;
                }
                let _ = run.child.kill();
                false
            });
        }
    }

    /// Stop every helper, for example when someone signs out.
    pub fn stop_all(&self) {
        if let Ok(mut runs) = self.runs.lock() {
            for (_, mut run) in runs.drain() {
                let _ = run.child.kill();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(who: &str, text: &str) -> Entry {
        Entry { who: who.into(), text: text.into(), detail: None, request: None, pictures: Vec::new() }
    }

    #[test]
    fn a_long_chat_shows_only_its_newest_lines() {
        let whole = || Chat { entries: (0..10).map(|n| said("tool", &format!("step {n}"))).collect(), open: Vec::new(), working: false, earlier: 0 };
        let chat = whole().newest(3);
        assert_eq!(chat.earlier, 7);
        assert_eq!(chat.entries.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["step 7", "step 8", "step 9"]);
        // A short chat is shown whole.
        let chat = whole().newest(300);
        assert_eq!((chat.entries.len(), chat.earlier), (10, 0));
    }

    #[test]
    fn recent_talk_keeps_the_last_messages_in_order() {
        let mut entries: Vec<Entry> = (0..9).map(|n| said("you", &format!("message {n}"))).collect();
        entries.push(said("tool", "Reading a file"));
        entries.push(said("helper", "All done"));
        let talk = recent_talk(&entries, "Mia");
        assert!(talk.starts_with("User: message 4") && talk.ends_with("Mia: All done"));
        assert!(!talk.contains("Reading a file"));
    }

    #[test]
    fn long_messages_are_cut_without_breaking_letters() {
        let talk = recent_talk(&[said("you", &"é".repeat(2000))], "Mia");
        assert!(talk.ends_with("[...]") && talk.chars().count() < 1600);
    }

    #[test]
    fn planet_done_blocks_are_read_and_hidden() {
        let text = "It works!\n\n<planet-done health=\"85\" carry-on=\"yes\">\nA shop with hats\nFiles: shop.js\nNext: sounds\n</planet-done>";
        let (shown, done) = split_done(text);
        let done = done.unwrap();
        assert_eq!(shown, "It works!");
        assert_eq!((done.summary.as_str(), done.notes.as_str()), ("A shop with hats", "Files: shop.js\nNext: sounds"));
        assert_eq!((done.health, done.carry_on), (Some(85), true));
    }

    #[test]
    fn choices_after_a_planet_done_block_stay() {
        let (shown, done) = split_done("Done.\n<planet-done health=\"90\" carry-on=\"no\">\nA menu\n</planet-done>\n<choices>\n- Yes\n- No\n</choices>");
        assert!(shown.starts_with("Done.") && shown.ends_with("</choices>") && !shown.contains("planet-done"));
        assert!(!done.unwrap().carry_on);
        assert_eq!(split_done("No block, 1 < 2"), ("No block, 1 < 2".to_string(), None));
    }

    #[test]
    fn half_written_blocks_stay_off_screen() {
        assert_eq!(showable("Done!\n<planet-d"), "Done!\n");
        assert_eq!(showable("Done!\n<planet-done health=\"8"), "Done!\n");
        assert_eq!(showable("1 < 2"), "1 < 2");
        assert_eq!(showable("Pick <choices>"), "Pick <choices>");
    }

    #[test]
    fn the_handoff_note_carries_the_notes() {
        let note = handoff_note("Menu is in menu.js", "");
        assert!(note.contains("Menu is in menu.js") && !note.contains("The last messages"));
    }

    #[test]
    fn helpers_saved_before_handoffs_still_load() {
        let old = r#"{"id":"h1","name":"Mia","hue":10,"created":1,"session":"s"}"#;
        let h: Helper = serde_json::from_str(old).unwrap();
        assert!(h.handoff.is_none());
    }
}
