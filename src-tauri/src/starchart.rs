//! The Star Chart: each project drawn as a solar system.
//!
//! Every project starts as one star of a random type. Each feature a helper builds is a planet,
//! and the helper designs that planet itself (name, type, color, distance, gravity, habitable or
//! not). A planet grows with the work spent on it. The system's age is counted in orbits (one
//! for each finished stretch of work) and a habitability meter shows how healthy the build is.
//!
//! Helpers use the Star Chart through a tiny tool server (MCP) that is Arcmin itself, started as
//! `arcmin --star-chart <system.json> <helper>`. The server only reads; Arcmin's app records a
//! claim once it sees that the tool call worked, so there is only ever one writer.
//!
//! The star types follow how astronomers sort real planetary systems: "Similar" (Normal here),
//! where neighbors are alike in size; Ordered, where planets grow larger the farther out they
//! are; Anti-Ordered, where they shrink; and Mixed, with no pattern. Binary and Multi-Star
//! systems have more than one sun, and now and then a project gets a Collapsed star: a black hole.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::profiles::{self, Profiles};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum StarKind {
    Normal,
    Ordered,
    AntiOrdered,
    Mixed,
    Binary,
    Multi,
    Collapsed,
}

impl StarKind {
    fn roll(seed: u64) -> StarKind {
        // Out of 100: Collapsed is the rare one.
        match seed % 100 {
            0..=25 => StarKind::Normal,
            26..=41 => StarKind::Ordered,
            42..=55 => StarKind::AntiOrdered,
            56..=71 => StarKind::Mixed,
            72..=85 => StarKind::Binary,
            86..=94 => StarKind::Multi,
            _ => StarKind::Collapsed,
        }
    }

    fn label(self) -> &'static str {
        match self {
            StarKind::Normal => "Normal (neighboring planets are alike in size)",
            StarKind::Ordered => "Ordered (planets grow larger the farther out they orbit)",
            StarKind::AntiOrdered => "Anti-Ordered (planets get smaller the farther out they orbit)",
            StarKind::Mixed => "Mixed (planet sizes follow no pattern)",
            StarKind::Binary => "Binary (two suns orbiting each other)",
            StarKind::Multi => "Multi-Star (three suns)",
            StarKind::Collapsed => "Collapsed (a black hole at the center)",
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Planet {
    pub id: String,
    /// The helper building it, and their name (kept after they go home).
    pub helper: String,
    pub builder: String,
    pub name: String,
    /// The feature it stands for, in plain words.
    pub feature: String,
    /// The planned feature this is one part of, when a big one was split up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_of: Option<String>,
    /// rocky, ocean, gas, ice, lava, desert, ringed or crystal.
    pub kind: String,
    /// A color like #7fd4ff.
    pub color: String,
    /// 1 (close to the star) to 10 (far out).
    pub distance: u8,
    /// low, medium or high.
    pub gravity: String,
    pub habitable: bool,
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub summary: Option<String>,
    pub created: u64,
}

impl Planet {
    fn is_part_of(&self, feature: &str) -> bool {
        self.part_of.as_deref().is_some_and(|f| f.trim().eq_ignore_ascii_case(feature.trim()))
    }
}

/// An idea a helper offered, flown in on a rocket.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Suggestion {
    pub id: String,
    pub helper: String,
    pub builder: String,
    pub idea: String,
    #[serde(default)]
    pub why: Option<String>,
    /// open, yes or no.
    pub state: String,
    pub created: u64,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct System {
    pub star: StarKind,
    pub seed: u64,
    #[serde(default)]
    pub orbits: u64,
    /// Stretches of work that ended well, and ones that ended in an error.
    #[serde(default)]
    pub good: u64,
    #[serde(default)]
    pub bad: u64,
    /// The latest health a helper reported when finishing a planet, 0-100.
    #[serde(default)]
    pub health: Option<u8>,
    /// Every token the helpers have spent on this project, on a planet or not.
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub planets: Vec<Planet>,
    #[serde(default)]
    pub suggestions: Vec<Suggestion>,
    #[serde(default = "yes")]
    pub offer_suggestions: bool,
    /// The features Kepler planned with the user; helpers pick from these.
    #[serde(default)]
    pub features: Vec<String>,
}

impl System {
    fn new(seed: u64) -> System {
        System {
            star: StarKind::roll(seed),
            seed,
            orbits: 0,
            good: 0,
            bad: 0,
            health: None,
            tokens: 0,
            planets: Vec::new(),
            suggestions: Vec::new(),
            offer_suggestions: true,
            features: Vec::new(),
        }
    }

    /// How healthy the build is, 0-100: what helpers last reported, pulled down by errors.
    pub fn habitability(&self) -> u8 {
        let finished = self.planets.iter().filter(|p| p.done).count() as f64;
        let base = match self.health {
            Some(h) => h as f64,
            None if self.planets.is_empty() => 20.0,
            None => (35.0 + finished * 10.0).min(80.0),
        };
        let ratio = (self.good as f64 + 1.0) / ((self.good + self.bad) as f64 + 1.0);
        (base * (0.6 + 0.4 * ratio)).round().clamp(0.0, 100.0) as u8
    }

    fn active(&self, helper: &str) -> Option<&Planet> {
        self.planets.iter().find(|p| p.helper == helper && !p.done)
    }

    /// The chart as text, for helpers. `team` is every helper's (id, name, specialty).
    fn describe(&self, me: &str, team: &[(String, String, Option<String>)]) -> String {
        let mut out = format!("Star: {}\nAge: {} orbits\n", self.star.label(), self.orbits);
        if self.planets.is_empty() {
            out.push_str("\nNo planets yet. Claim the first one with claim_planet before you start building a feature.\n");
        } else {
            out.push_str("\nPlanets (distance 1 is closest to the star):\n");
            let mut planets: Vec<&Planet> = self.planets.iter().collect();
            planets.sort_by_key(|p| p.distance);
            for p in planets {
                let who = if p.helper == me { "you".to_string() } else { p.builder.clone() };
                let state = if p.done {
                    format!("finished{}", p.summary.as_ref().map(|s| format!(": {s}")).unwrap_or_default())
                } else {
                    "being built".to_string()
                };
                out.push_str(&format!(
                    "- {} ({} {}, distance {}, {} gravity, {}) by {}, {}. Feature: {}\n",
                    p.name,
                    p.color,
                    p.kind,
                    p.distance,
                    p.gravity,
                    if p.habitable { "habitable" } else { "not habitable" },
                    who,
                    state,
                    p.feature
                ));
            }
        }
        let open: Vec<&String> = self
            .features
            .iter()
            .filter(|f| !self.planets.iter().any(|p| p.is_part_of(f) || p.feature.eq_ignore_ascii_case(f) || f.to_lowercase().contains(&p.name.to_lowercase())))
            .collect();
        if !open.is_empty() {
            out.push_str("\nPlanned features nobody has claimed yet (from the plan made with the user):\n");
            for f in open {
                out.push_str(&format!("- {f}\n"));
            }
        }
        let split: Vec<(&String, Vec<String>)> = self
            .features
            .iter()
            .map(|f| {
                let parts = self.planets.iter().filter(|p| p.is_part_of(f));
                (f, parts.map(|p| format!("{} ({})", p.name, if p.done { "finished" } else { "being built" })).collect::<Vec<_>>())
            })
            .filter(|(_, parts)| !parts.is_empty())
            .collect();
        if !split.is_empty() {
            out.push_str("\nPlanned features being built in parts (if something is still missing from one, claim it as another part):\n");
            for (f, parts) in split {
                out.push_str(&format!("- {f}: {}\n", parts.join(", ")));
            }
        }
        if !team.is_empty() {
            out.push_str("\nThe team:\n");
            for (id, name, specialty) in team {
                let who = if id == me { format!("{name} (you)") } else { name.clone() };
                out.push_str(&format!("- {who}: {}\n", specialty.as_deref().unwrap_or("no specialty yet")));
            }
        }
        if let Some(p) = self.active(me) {
            out.push_str(&format!("\nYou're building {} right now. When it works, finish it with a planet-done block in your closing message.\n", p.name));
        }
        if !self.offer_suggestions {
            out.push_str("\nThe user turned rocket suggestions off for now.\n");
        }
        out
    }
}

/// The view the screen gets: the system plus its habitability.
#[derive(Serialize)]
pub struct SystemView {
    #[serde(flatten)]
    pub system: System,
    pub habitability: u8,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

/// Stir a number so every digit of it changes from one value to the next (SplitMix64).
fn stir(n: u64) -> u64 {
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_1A85);
    z ^ (z >> 31)
}

/// The number a new solar system grows from. The clock alone won't do: Windows counts time in
/// steps of 100, so its last two digits never change and every project rolled the same star.
/// Kept under 2^52 so the window can read it exactly.
fn fresh_seed() -> u64 {
    stir(nanos() as u64) % (1u64 << 52)
}

fn read(file: &Path) -> Option<System> {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok())
}

pub fn system_file(app: &AppHandle, project: &str) -> Result<PathBuf, String> {
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let dir = profiles::profile_dir(app, &profile.id)?.join("projects").join(project);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("system.json"))
}

fn text(input: &Value, key: &str, max: usize) -> String {
    input[key].as_str().unwrap_or("").trim().chars().take(max).collect()
}

const KINDS: [&str; 8] = ["rocky", "ocean", "gas", "ice", "lava", "desert", "ringed", "crystal"];

fn clean_color(c: &str) -> Option<String> {
    let hex = c.trim().trim_start_matches('#');
    (hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit())).then(|| format!("#{}", hex.to_ascii_lowercase()))
}

/// Check a claim; the problem in plain words if it can't be made.
fn check_claim(system: &System, helper: &str, input: &Value) -> Result<(), String> {
    if let Some(p) = system.active(helper) {
        return Err(format!("You're still building {}. When it works, finish it with a planet-done block in your closing message, then claim the next one.", p.name));
    }
    let name = text(input, "name", 40);
    if name.is_empty() {
        return Err("Give the planet a name.".into());
    }
    if system.planets.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
        return Err(format!("There's already a planet called {name}. Pick another name."));
    }
    if text(input, "feature", 200).is_empty() {
        return Err("Say which feature the planet stands for.".into());
    }
    Ok(())
}

#[derive(Default)]
pub struct StarChart {
    lock: Mutex<()>,
    /// Planets each helper has worked on since their last stretch of work ended, so the work
    /// can be shared out between them: (project, helper) -> planet ids.
    touched: Mutex<std::collections::HashMap<(String, String), Vec<String>>>,
}

impl StarChart {
    pub fn get(&self, app: &AppHandle, project: &str) -> Result<SystemView, String> {
        let _g = self.lock.lock().map_err(|_| "busy")?;
        let file = system_file(app, project)?;
        let system = match read(&file) {
            Some(s) => s,
            None => {
                let mut s = System::new(fresh_seed());
                s.offer_suggestions = crate::settings::get(app).suggestions;
                let _ = std::fs::write(&file, serde_json::to_string_pretty(&s).unwrap_or_default());
                s
            }
        };
        let habitability = system.habitability();
        Ok(SystemView { system, habitability })
    }

    /// The planet a helper is building right now.
    pub fn building(&self, app: &AppHandle, project: &str, helper: &str) -> Option<String> {
        let _g = self.lock.lock().ok()?;
        read(&system_file(app, project).ok()?)?.active(helper).map(|p| p.name.clone())
    }

    fn edit<R>(&self, app: &AppHandle, project: &str, f: impl FnOnce(&mut System) -> R) -> Result<R, String> {
        let _g = self.lock.lock().map_err(|_| "busy")?;
        let file = system_file(app, project)?;
        let mut system = read(&file).unwrap_or_else(|| System::new(fresh_seed()));
        let out = f(&mut system);
        std::fs::write(&file, serde_json::to_string_pretty(&system).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let _ = app.emit("system", json!({ "project": project }));
        Ok(out)
    }

    /// A star chart tool call that worked: record what it did.
    fn touch(&self, project: &str, helper: &str, planet: &str) {
        if let Ok(mut t) = self.touched.lock() {
            let list = t.entry((project.to_string(), helper.to_string())).or_default();
            if !list.iter().any(|p| p == planet) {
                list.push(planet.to_string());
            }
        }
    }

    pub fn apply(&self, app: &AppHandle, project: &str, helper: &str, builder: &str, tool: &str, input: &Value) {
        let touched = self.edit(app, project, |s| match tool {
            "claim_planet" => {
                if check_claim(s, helper, input).is_err() {
                    return None;
                }
                let kind = text(input, "type", 20).to_lowercase();
                let gravity = text(input, "gravity", 10).to_lowercase();
                s.planets.push(Planet {
                    id: format!("p{:x}", nanos()),
                    helper: helper.to_string(),
                    builder: builder.to_string(),
                    name: text(input, "name", 40),
                    feature: text(input, "feature", 200),
                    part_of: Some(text(input, "part_of", 200)).filter(|f| !f.is_empty()),
                    kind: if KINDS.contains(&kind.as_str()) { kind } else { "rocky".into() },
                    color: clean_color(input["color"].as_str().unwrap_or("")).unwrap_or_else(|| "#8fb8ff".into()),
                    distance: input["distance"].as_u64().unwrap_or(5).clamp(1, 10) as u8,
                    gravity: if ["low", "medium", "high"].contains(&gravity.as_str()) { gravity } else { "medium".into() },
                    habitable: input["habitable"].as_bool().unwrap_or(false),
                    tokens: 0,
                    done: false,
                    summary: None,
                    created: now(),
                });
                s.planets.last().map(|p| p.id.clone())
            }
            "finish_planet" => {
                let mut id = None;
                if let Some(p) = s.planets.iter_mut().find(|p| p.helper == helper && !p.done) {
                    p.done = true;
                    let summary = text(input, "summary", 200);
                    p.summary = (!summary.is_empty()).then_some(summary);
                    id = Some(p.id.clone());
                }
                if let Some(h) = input["habitability"].as_u64() {
                    s.health = Some(h.min(100) as u8);
                }
                id
            }
            "suggest" => {
                let idea = text(input, "idea", 400);
                if idea.is_empty() || !s.offer_suggestions {
                    return None;
                }
                let why = text(input, "why", 300);
                s.suggestions.push(Suggestion {
                    id: format!("s{:x}", nanos()),
                    helper: helper.to_string(),
                    builder: builder.to_string(),
                    idea,
                    why: (!why.is_empty()).then_some(why),
                    state: "open".into(),
                    created: now(),
                });
                None
            }
            _ => None,
        });
        if let Ok(Some(planet)) = touched {
            self.touch(project, helper, &planet);
        }
    }

    /// A stretch of work ended: the system ages an orbit, and the planets the helper worked on
    /// grow, sharing the work spent between them.
    pub fn turn_done(&self, app: &AppHandle, project: &str, helper: &str, tokens: u64, is_error: bool) {
        let mut worked = self
            .touched
            .lock()
            .ok()
            .and_then(|mut t| t.remove(&(project.to_string(), helper.to_string())))
            .unwrap_or_default();
        let _ = self.edit(app, project, |s| {
            s.orbits += 1;
            // Older systems counted only planet work: start the total from that.
            s.tokens = s.tokens.max(s.planets.iter().map(|p| p.tokens).sum()) + tokens;
            if is_error {
                s.bad += 1;
            } else {
                s.good += 1;
            }
            if let Some(p) = s.active(helper) {
                if !worked.contains(&p.id) {
                    worked.push(p.id.clone());
                }
            }
            if worked.is_empty() {
                return;
            }
            let share = tokens / worked.len() as u64;
            for p in s.planets.iter_mut().filter(|p| worked.contains(&p.id)) {
                p.tokens += share;
            }
        });
    }

    /// The user's answer to a rocket: the helper and idea, if they said yes.
    pub fn answer(&self, app: &AppHandle, project: &str, id: &str, yes: bool) -> Result<Option<(String, String)>, String> {
        self.edit(app, project, |s| {
            let sug = s.suggestions.iter_mut().find(|x| x.id == id)?;
            sug.state = if yes { "yes" } else { "no" }.into();
            yes.then(|| (sug.helper.clone(), sug.idea.clone()))
        })
    }

    /// The features from the project's plan.
    pub fn set_plan(&self, app: &AppHandle, project: &str, features: Vec<String>) {
        let _ = self.edit(app, project, |s| s.features = features);
    }

    pub fn set_offer(&self, app: &AppHandle, project: &str, on: bool) -> Result<(), String> {
        self.edit(app, project, |s| s.offer_suggestions = on)
    }

    /// A helper went home: their rockets go with them. Their planets stay.
    pub fn helper_left(&self, app: &AppHandle, project: &str, helper: &str) {
        let _ = self.edit(app, project, |s| s.suggestions.retain(|x| !(x.helper == helper && x.state == "open")));
    }
}

/// The Claude Code settings that give a helper the Star Chart tools.
pub fn mcp_config(app: &AppHandle, project: &str, helper: &str, roblox: bool) -> Result<PathBuf, String> {
    let file = system_file(app, project)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut config = json!({
        "mcpServers": {
            "starchart": {
                "type": "stdio",
                "command": exe.to_string_lossy(),
                "args": ["--star-chart", file.to_string_lossy(), helper],
            }
        }
    });
    // Roblox Studio comes with its own connector: with it, helpers see and edit the open place
    // directly in Studio. It's a lot to read at every step, so only Roblox projects get it.
    if let Some(studio) = roblox_studio_connector().filter(|_| roblox) {
        config["mcpServers"]["Roblox_Studio"] = studio;
    }
    let path = file.with_file_name(format!("starchart-{helper}.json"));
    std::fs::write(&path, serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Roblox Studio's connector, if Studio is installed on this computer.
pub(crate) fn roblox_studio_connector() -> Option<serde_json::Value> {
    if !cfg!(windows) {
        return None;
    }
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Roblox");
    dir.join("mcp.bat").is_file().then(|| {
        json!({
            "type": "stdio",
            "command": "cmd.exe",
            // The same form Roblox gives in its own setup steps; cd takes paths with spaces as they are.
            "args": ["/c", "cd /d %LOCALAPPDATA%\\Roblox && .\\mcp.bat"],
        })
    })
}

/// What the helpers are told about the Star Chart.
const GUIDE: &str = "Arcmin draws this project as a solar system, and you help build it. You have Star Chart \
tools (starchart):
- star_chart shows the system: its star, its age, and every planet with who is building it.
- claim_planet: each feature is a planet. Before you start building a new feature, look at the chart and \
claim it. You choose what to build next yourself when the user leaves it open. Name the planet after the \
task itself, in 2 to 4 plain words the user would use for it, like \"Shop shelves\" or \"Save and load\": \
never an invented or space-sounding name, because the name is how the user finds their work. Its look is \
yours to design, in your own taste, to fit the feature: its type, color, distance from the star \
(1 close in for core features, 10 far out for extras), gravity, and whether it's habitable (people spend \
time on it directly, like a screen or a level) or not (it works behind the scenes). Don't claim a planet \
another helper is already building, and build one at a time. Keep planets small: one piece the user can see or \
try, that you can build and test in one go. When a feature is bigger than that (a shop, a level, a whole page \
with accounts), split it and claim one part at a time, with part_of set to the planned feature's exact words: \
for a shop, first the shelves and prices, then buying, then saving what they own. Each part must work by itself. \
Don't split something small just to have more planets.
  Claim in the same step as your first real work on it, not in a step of its own. Open the chart first only when \
you have teammates or are choosing what to build yourself. A small change to something already built isn't a new planet.
- Finishing a planet: when the feature works and you've tested it, end your closing message to the user with this \
block (before any choices block). The user doesn't see it:
<planet-done carry-on=\"no\">
One line: what the feature does now
</planet-done>
  carry-on is yes only \
if the user already asked for more after this planet, like the other parts of the feature: then Arcmin brings you \
straight back for it, so end your turn instead of claiming it now. When Arcmin has told you the conversation is \
getting long, add handoff notes under the summary line.
- suggest: the user likes getting your ideas, and they only arrive through this tool. While you build, notice \
what would make the project better that nobody asked for: a missing feature, a nicer way to do something, a \
problem waiting to happen. Each time you finish a planet, if you have one worth their time, send it with suggest \
(one short idea and why) before your closing message. It flies to the user on a rocket, and you can have one \
waiting at a time. Don't build it and don't put it in your message or your choices instead; build it only if \
they say yes. No real idea, no rocket.
- design_mockups: Arcmin shows the user pictures of how something could look, and they pick. Whenever you \
start something people will see (a screen, menu, HUD, page, icon set, logo, place, building, creature, item or \
vehicle), start Design Mockups for it first, without asking. How to do it well:
  1. Know what's out there first. Early on, before the first mockups, look up at least 3 real, popular, \
current products like this one (games of the same kind on the same platform; websites in the same line of \
work; apps or software for the same job) and how their screens are laid out, shaped, colored and lettered. \
Keep what you learn in design/research.md in the project so the whole team has it, and read that file if \
it's already there.
  2. When the user shows you a picture of something they like or compete with, that counts most. Copy it \
into design/references in the project, note in design/research.md what it does that they like, and give the \
full paths of the ones that matter as references.
  3. Offer 2 options, your two best: each one something this user would really want for this project, close \
to what they've described and shown you and to what people expect from this kind of product. They should be \
clearly different from each other, but neither is there just to be different. Never glossy, glowing, \
glassy, realistic or film-like unless the user asked for it.
  Use kind \"screen\" for anything flat (screens, menus, HUDs, pages, icons, logos): it's drawn as a real \
layout with real words, so say what is where, the actual labels, colors and lettering. Use kind \"scene\" for \
places and objects: it's painted, so describe shapes, colors, materials, layout and camera, with no people and \
no writing, simple enough to build; skip mockups for human characters.
  The user picks one, then sees 2 fine-tuned versions beside it, twice, and can stop early. After calling it, \
tell the user in one short line that their mockups are on the way and that the Design Mockups button opens \
them; then work only on parts that don't depend on the look, or stop and wait. When the final pick arrives \
as a message, look at the picture with Read and build to match it. If they didn't like any, find out why \
before making more. Skip mockups for small tweaks and for work nobody sees.
- set_specialty: when the user tells you what to specialize in (\"I want you to focus on UI design\"), \
record it with set_specialty, then work mostly in that area.
Never mention these tools by name to the user; just talk about planets if it comes up.";

/// Can this computer make any mockups: painted with Image Studio, or drawn with its browser?
fn can_mock_up() -> bool {
    crate::images::SUPPORTED || crate::drawing::browser().is_some()
}

/// The guide for this computer: without a way to make them there are no Design Mockups to offer.
pub fn guide() -> String {
    if can_mock_up() { GUIDE.to_string() } else { without_mockups(GUIDE) }
}

fn without_mockups(guide: &str) -> String {
    match (guide.find("- design_mockups:"), guide.find("- set_specialty:")) {
        (Some(from), Some(to)) if from < to => format!("{}{}", &guide[..from], &guide[to..]),
        _ => guide.to_string(),
    }
}

fn helper_tools() -> Value {
    let mut list = tools();
    if !can_mock_up() {
        if let Some(list) = list.as_array_mut() {
            list.retain(|tool| tool["name"] != "design_mockups");
        }
    }
    list
}

// ---------- The tool server helpers talk to ----------

fn tools() -> Value {
    json!([
        {
            "name": "design_mockups",
            "description": "Start Design Mockups: Arcmin makes pictures of your 2 best directions for what you're about to build. The user picks one, then fine-tunes it over two more rounds of 2. You get their final pick as a message with the picture's path, to use as your reference. Research similar products first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "subject": { "type": "string", "description": "What the mockups show, in a few words, like \"Space station hub\"" },
                    "brief": { "type": "string", "description": "What the project is, who it's for, what this part does and must contain, and everything the user has said or shown about how they want it to look, likes and dislikes included" },
                    "kind": { "type": "string", "enum": ["screen", "scene"], "description": "screen: anything flat (screens, menus, HUDs, web pages, icons, logos), drawn as a real layout with words. scene: places and objects, painted" },
                    "research": { "type": "string", "description": "What you found by looking at real, popular, current products like this one: at least 3 by name, and the specific layouts, shapes, colors, outlines and lettering they share that fit here" },
                    "references": { "type": "array", "maxItems": 4, "items": { "type": "string" }, "description": "Full paths of pictures to look at while drawing: ones the user shared of things they like or compete with" },
                    "made_in": { "type": "string", "enum": ["roblox", "game", "website", "app", "software", "other"], "description": "Where it will be built: roblox (a Roblox game), game (another game), website, app (a phone app), software (a desktop program or web tool), or other. The pictures are made to look like that." },
                    "shape": { "type": "string", "enum": ["square", "wide", "tall"], "description": "Picture shape: wide for places, game screens, websites and software; tall for phone screens; square for single objects, icons and logos" },
                    "options": {
                        "type": "array",
                        "minItems": 2,
                        "maxItems": 2,
                        "description": "Exactly 2: your two best directions, clearly different from each other",
                        "items": {
                            "type": "object",
                            "properties": {
                                "label": { "type": "string", "description": "2 to 4 words naming the direction, like \"Cozy retro-futurism\"" },
                                "prompt": { "type": "string", "description": "For a screen: what is where, the real words and numbers on it, the colors, the shape of buttons and panels, the lettering. For a scene: its shapes, colors, materials, layout, light and camera, with no people and no writing. Under 120 words." }
                            },
                            "required": ["label", "prompt"]
                        }
                    }
                },
                "required": ["subject", "brief", "made_in", "kind", "research", "options"]
            }
        },
        {
            "name": "star_chart",
            "_meta": { "anthropic/alwaysLoad": true },
            "description": "See the project's solar system: the star, its age, and every planet (feature) with who is building it and whether it's finished.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "claim_planet",
            // There from the start, so helpers don't spend a step looking it up.
            "_meta": { "anthropic/alwaysLoad": true },
            "description": "Claim the feature you're about to build as your planet, and design the planet. Build one planet at a time.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "What this task is, in 2 to 4 plain words, like \"Shop shelves\". Not an invented or space-sounding name" },
                    "feature": { "type": "string", "description": "The feature it stands for, or the one part of it you're building now, in plain words" },
                    "part_of": { "type": "string", "description": "Only when this is one part of a bigger planned feature: that feature's exact words from the chart" },
                    "type": { "type": "string", "enum": KINDS },
                    "color": { "type": "string", "description": "Its main color as a hex code, like #7fd4ff" },
                    "distance": { "type": "integer", "minimum": 1, "maximum": 10, "description": "1 orbits close to the star (core features), 10 far out (extras)" },
                    "gravity": { "type": "string", "enum": ["low", "medium", "high"] },
                    "habitable": { "type": "boolean", "description": "true if people spend time on it directly (a screen, a level), false if it works behind the scenes" }
                },
                "required": ["name", "feature", "type", "color", "distance", "gravity", "habitable"]
            }
        },
        {
            "name": "set_specialty",
            "description": "Record what the user wants you to specialize in on this team, like UI design or sound.",
            "inputSchema": {
                "type": "object",
                "properties": { "specialty": { "type": "string", "description": "A few words, like \"UI design\"" } },
                "required": ["specialty"]
            }
        },
        {
            "name": "suggest",
            // There from the start: helpers never went looking for it, so no rocket ever flew.
            "_meta": { "anthropic/alwaysLoad": true },
            "description": "Offer the user one idea they didn't ask for. It reaches them on a rocket; build it only if they say yes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "idea": { "type": "string", "description": "The idea in one or two plain sentences" },
                    "why": { "type": "string", "description": "Why it would help, in one sentence" }
                },
                "required": ["idea"]
            }
        }
    ])
}

/// Every helper on the project: (id, name, specialty), read from helpers.json beside system.json.
fn team(file: &Path) -> Vec<(String, String, Option<String>)> {
    let Some(text) = std::fs::read_to_string(file.with_file_name("helpers.json")).ok() else { return Vec::new() };
    let list: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
    list.iter()
        .filter_map(|h| {
            Some((h["id"].as_str()?.to_string(), h["name"].as_str()?.to_string(), h["specialty"].as_str().map(str::to_string)))
        })
        .collect()
}

fn call(file: &Path, helper: &str, name: &str, input: &Value) -> Result<String, String> {
    let system = read(file).ok_or("The Star Chart isn't ready yet. Try again in a moment.")?;
    match name {
        "star_chart" => Ok(system.describe(helper, &team(file))),
        "set_specialty" => {
            let specialty = text(input, "specialty", 60);
            if specialty.is_empty() {
                return Err("Say what the specialty is.".into());
            }
            Ok(format!("Got it: your specialty is now {specialty}."))
        }
        "claim_planet" => {
            check_claim(&system, helper, input)?;
            Ok(format!(
                "Claimed {}. It now orbits at distance {}. Build the feature, then finish it with a planet-done block in your closing message.",
                text(input, "name", 40),
                input["distance"].as_u64().unwrap_or(5).clamp(1, 10)
            ))
        }
        "finish_planet" => Err("Finish a planet with a planet-done block in your closing message instead.".into()),
        "design_mockups" => {
            crate::mockups::check(input)?;
            let open = crate::mockups::read_all(&file.with_file_name("mockups"))
                .into_iter()
                .any(|s| s.helper == helper && s.open());
            if open {
                return Err("Your last mockups are still waiting for the user's pick. Keep working on other parts until it arrives.".into());
            }
            Ok(format!(
                "Design Mockups for {} started: your 2 options are being made now, and the user will pick one and fine-tune it. \
                 Tell the user in one short line that their mockups are on the way and to press Design Mockups to pick. Don't \
                 build the look until their final pick arrives as a message.",
                text(input, "subject", 80)
            ))
        }
        "suggest" => {
            if !system.offer_suggestions {
                return Err("The user turned suggestions off for now. Don't offer ideas unless they ask.".into());
            }
            if system.suggestions.iter().any(|s| s.helper == helper && s.state == "open") {
                return Err("Your last idea is still waiting for an answer. Offer another one later.".into());
            }
            if text(input, "idea", 400).is_empty() {
                return Err("Write the idea.".into());
            }
            Ok("Your idea is on its way to the user by rocket. Keep working; you'll hear back if they want it.".into())
        }
        other => Err(format!("There's no tool called {other}.")),
    }
}

/// Run as a Star Chart tool server for one helper.
pub fn serve(args: &[String]) {
    let (Some(file), Some(helper)) = (args.first(), args.get(1)) else { return };
    let file = PathBuf::from(file);
    let helper = helper.clone();
    serve_tools("starchart", helper_tools(), move |name, input| call(&file, &helper, name, input));
}

/// Run as Kepler's tool server: setting up new projects.
pub fn serve_kepler(args: &[String]) {
    let file = args.first().map(PathBuf::from);
    serve_tools("arcmin", kepler_tools(), move |name, input| match name {
        "create_project" => {
            let name = text(input, "name", 60);
            if name.is_empty() {
                return Err("Give the project a name.".into());
            }
            let kind = text(input, "kind", 10);
            if !["game", "website", "app", "mix"].contains(&kind.as_str()) {
                return Err("kind must be game, website, app or mix.".into());
            }
            let taken = file
                .as_ref()
                .and_then(|f| std::fs::read_to_string(f).ok())
                .and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok())
                .is_some_and(|list| list.iter().any(|p| p["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&name))));
            if taken {
                return Err(format!("There's already a project called {name}. Ask the user for another name."));
            }
            Ok(format!(
                "{name} is set up. It's on the user's Projects board in Planning, with an Open button right here in the conversation. Tell them that inside the project they can hire helpers, each with a specialty."
            ))
        }
        other => Err(format!("There's no tool called {other}.")),
    });
}

fn kepler_tools() -> Value {
    json!([{
        "name": "create_project",
        "description": "Set up the user's new project in Arcmin once they've agreed to the plan. It appears on their Projects board.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "The project's name" },
                "kind": { "type": "string", "enum": ["game", "website", "app", "mix"] },
                "brief": { "type": "string", "description": "The plan in a few plain sentences: what it is, who it's for, where it's built, the language or tools and why, and the time estimate" },
                "features": { "type": "array", "items": { "type": "string" }, "description": "The features to build, each a few plain words. Each becomes a planet." }
            },
            "required": ["name", "kind", "brief", "features"]
        }
    }])
}

/// MCP over stdin and stdout, one JSON message per line.
fn serve_tools(server: &str, tools: Value, call: impl Fn(&str, &Value) -> Result<String, String>) {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = msg.get("id").cloned() else { continue }; // a notification: nothing to answer
        let method = msg["method"].as_str().unwrap_or("");
        let reply = match method {
            "initialize" => json!({
                "jsonrpc": "2.0", "id": id,
                "result": {
                    "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": server, "version": env!("CARGO_PKG_VERSION") }
                }
            }),
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tools } }),
            "tools/call" => {
                let name = msg["params"]["name"].as_str().unwrap_or("");
                let input = msg["params"]["arguments"].clone();
                let (text, is_error) = match call(name, &input) {
                    Ok(t) => (t, false),
                    Err(e) => (e, true),
                };
                json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{ "type": "text", "text": text }], "isError": is_error } })
            }
            _ => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("Unknown method {method}") } }),
        };
        if writeln!(stdout, "{reply}").and_then(|_| stdout.flush()).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod guide_tests {
    use super::*;

    #[test]
    fn mockups_leave_the_guide_cleanly() {
        let guide = without_mockups(GUIDE);
        assert!(!guide.contains("design_mockups") && !guide.contains("Design Mockups"));
        assert!(guide.contains("- suggest:") && guide.contains("- set_specialty:"));
    }

    #[test]
    fn stars_vary_even_when_the_clock_moves_in_steps() {
        // Windows clocks tick in hundreds of nanoseconds; black holes must stay the rare one.
        let mut collapsed = 0;
        let mut kinds = Vec::new();
        for i in 0..2000u64 {
            let star = StarKind::roll(stir(1_800_000_000_000_000_000 + i * 7_300) % (1u64 << 52));
            if star == StarKind::Collapsed {
                collapsed += 1;
            }
            if !kinds.contains(&star) {
                kinds.push(star);
            }
        }
        assert_eq!(kinds.len(), 7);
        assert!((40..=170).contains(&collapsed), "{collapsed} black holes out of 2000");
    }

    #[test]
    fn parts_stay_under_their_planned_feature() {
        let mut system = System::new(1);
        system.features = vec!["Shop".into(), "Music".into()];
        let planet = json!({
            "id": "p1", "helper": "h1", "builder": "Mia", "name": "Shelves", "feature": "Shelves and prices", "part_of": "shop",
            "kind": "rocky", "color": "#ffffff", "distance": 2, "gravity": "low", "habitable": true, "done": true, "created": 1
        });
        system.planets.push(serde_json::from_value(planet).unwrap());
        let chart = system.describe("h1", &[]);
        assert!(chart.contains("- Shop: Shelves (finished)"));
        let unclaimed = chart.split("nobody has claimed yet").nth(1).unwrap().split("being built in parts").next().unwrap();
        assert!(unclaimed.contains("- Music") && !unclaimed.contains("- Shop"));
    }
}
