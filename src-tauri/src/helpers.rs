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
use std::path::PathBuf;
use std::process::{Child, ChildStdin};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::kepler;
use crate::profiles::{self, Profiles};
use crate::projects::Projects;
use crate::starchart::{self, StarChart};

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
}

/// A helper's conversation, and which of its questions still need an answer.
#[derive(Serialize)]
pub struct Chat {
    pub entries: Vec<Entry>,
    pub open: Vec<String>,
    pub working: bool,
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
}

#[derive(Default)]
pub struct Helpers {
    runs: Mutex<HashMap<String, Run>>,
    files: Mutex<()>,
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

/// Who a helper is, added to Claude Code's own instructions.
fn persona(name: &str, project: &crate::projects::Project, specialty: Option<&str>) -> String {
    let mut extra = String::new();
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
        guide = starchart::GUIDE
    )
}

fn file_name(input: &Value, key: &str) -> Option<String> {
    input[key]
        .as_str()
        .and_then(|p| std::path::Path::new(p).file_name())
        .map(|f| f.to_string_lossy().into_owned())
}

/// What a helper is doing with a tool, in plain words, plus the exact detail (a command, a path).
fn describe(name: &str, input: &Value) -> (String, Option<String>) {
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
fn doing(name: &str, input: &Value) -> String {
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
fn ask_label(name: &str, tool: &str, input: &Value) -> (String, Option<String>) {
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
    pub fn send(&self, app: &AppHandle, project: &str, helper: &str, text: &str) -> Result<(), String> {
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
        self.append(app, project, helper, Entry { who: "you".into(), text: text.to_string(), detail: None, request: None });
        self.write(helper, &json!({ "type": "user", "message": { "role": "user", "content": text } }))?;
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
        self.append(app, project, helper, Entry { who: "note".into(), text: note.to_string(), detail: None, request: None });
        self.write(helper, &json!({ "type": "user", "message": { "role": "user", "content": text } }))?;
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
        let helper = {
            let _g = self.files.lock().map_err(|_| "busy")?;
            load(app, project_id)?.into_iter().find(|h| h.id == helper_id).ok_or("That helper went home.")?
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
            "--allowedTools",
            "mcp__starchart",
            // Claude in Chrome: helpers can open and test pages in the user's Chrome.
            "--chrome",
            "--mcp-config",
        ]);
        cmd.arg(starchart::mcp_config(app, project_id, helper_id)?);
        crate::settings::get(app).claude_args(&mut cmd, false);
        cmd.arg("--append-system-prompt");
        cmd.arg(persona(&helper.name, &project, helper.specialty.as_deref()));
        if let Some(session) = &helper.session {
            cmd.args(["--resume", session]);
        }
        cmd.current_dir(&folder);
        let mut child = cmd.spawn().map_err(kepler::start_problem)?;
        let stdout = child.stdout.take().ok_or("no output from Claude Code")?;
        let stderr = child.stderr.take().ok_or("no error output from Claude Code")?;
        let stdin = child.stdin.take().ok_or("no input to Claude Code")?;

        let (app2, project2, helper2, name) = (app.clone(), project_id.to_string(), helper_id.to_string(), helper.name.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Ok(event) = serde_json::from_str::<Value>(&line) {
                    app2.state::<Helpers>().handle(&app2, &project2, &helper2, &name, &event);
                }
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
            if !text.trim().is_empty() {
                let _ = app3.emit("helper", Event { project: project3, helper: helper3, out: Out::Problem { text } });
            }
        });

        self.runs
            .lock()
            .map_err(|_| "busy")?
            .insert(helper_id.to_string(), Run { project: project_id.to_string(), child, stdin, busy: false, pending: HashMap::new(), chart: HashMap::new() });
        Ok(())
    }

    fn handle(&self, app: &AppHandle, project: &str, helper: &str, name: &str, event: &Value) {
        let emit = |out: Out| {
            let _ = app.emit("helper", Event { project: project.to_string(), helper: helper.to_string(), out });
        };
        let save = |who: &str, text: String, detail: Option<String>, request: Option<String>| {
            self.append(app, project, helper, Entry { who: who.into(), text, detail, request });
        };
        match event["type"].as_str().unwrap_or("") {
            "system" if event["subtype"] == "init" => {
                if let Some(id) = event["session_id"].as_str() {
                    self.set_session(app, project, helper, id);
                }
            }
            "stream_event" => {
                let e = &event["event"];
                match e["type"].as_str().unwrap_or("") {
                    "content_block_start" if e["content_block"]["type"] == "text" => emit(Out::TextStart),
                    "content_block_delta" if e["delta"]["type"] == "text_delta" => {
                        if let Some(text) = e["delta"]["text"].as_str() {
                            emit(Out::Delta { text: text.to_string() });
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
                for block in event["message"]["content"].as_array().cloned().unwrap_or_default() {
                    match block["type"].as_str().unwrap_or("") {
                        "text" => {
                            if let Some(text) = block["text"].as_str().filter(|t| !t.trim().is_empty()) {
                                save("helper", text.to_string(), None, None);
                                emit(Out::Text { text: text.to_string() });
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
                        Some((tool, input)) => app.state::<StarChart>().apply(app, project, helper, name, &tool, &input),
                        None => {}
                    }
                }
            }
            "rate_limit_event" => kepler::record_usage(app, event),
            "result" => {
                if let Ok(mut runs) = self.runs.lock() {
                    if let Some(run) = runs.get_mut(helper) {
                        run.busy = false;
                        run.pending.clear();
                    }
                }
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
            }
            _ => {}
        }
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
        self.append(app, project, helper, Entry { who: "note".into(), text: text.clone(), detail: None, request: Some(request.to_string()) });
        let _ = app.emit("helper", Event { project: project.into(), helper: helper.into(), out: Out::Answered { request: request.into(), text } });
        Ok(())
    }

    /// Stop what a helper is doing. The conversation is kept, and so is the helper.
    pub fn stop(&self, app: &AppHandle, project: &str, helper: &str) {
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
        self.append(app, project, helper, Entry { who: "note".into(), text: "You stopped them".into(), detail: None, request: None });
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
