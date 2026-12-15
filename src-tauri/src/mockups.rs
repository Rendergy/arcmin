//! Design Mockups: before a helper builds something people will see, it sketches 10 directions
//! with Image Studio. The user picks one, gets 4 deeper takes on it, picks again, then chooses
//! between 2 final takes. The final pick is copied into the project folder and handed back to the
//! helper as its visual reference.
//!
//! Sets live in the project's Arcmin folder: projects/<id>/mockups/<set>/set.json, beside the
//! pictures. The helper writes round one's descriptions; Arcmin writes the deeper rounds with
//! Claude, so the user never waits on the helper between rounds.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::images::{self, Out, Paint};
use crate::profiles::{self, Profiles};

/// How many pictures each round has.
pub const ROUNDS: [usize; 3] = [10, 4, 2];

#[derive(Serialize, Deserialize, Clone)]
pub struct Shot {
    pub label: String,
    pub prompt: String,
    /// "waiting", "painting", "checking", "done" or "failed".
    pub state: String,
    #[serde(default)]
    pub path: String,
    /// How many times it has been painted: a picture with writing or people is painted again.
    #[serde(default)]
    pub tries: u32,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Round {
    pub shots: Vec<Shot>,
    pub pick: Option<usize>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct MockupSet {
    pub id: String,
    pub project: String,
    pub helper: String,
    pub helper_name: String,
    pub subject: String,
    pub brief: String,
    /// Where it will be built ("roblox", "game", "website", "app" or "other"), which sets the art style.
    #[serde(default)]
    pub made_in: String,
    /// "square", "wide" or "tall".
    pub shape: String,
    pub created: u64,
    pub rounds: Vec<Round>,
    /// "needs_setup" (Image Studio isn't downloaded), "painting", "picking", "thinking" (writing
    /// the next round), "done" or "skipped".
    pub state: String,
    /// The final picture, in the project folder.
    #[serde(default)]
    pub final_path: Option<String>,
    #[serde(default)]
    pub problem: Option<String>,
}

impl MockupSet {
    fn open(&self) -> bool {
        !matches!(self.state.as_str(), "done" | "skipped")
    }
}

#[derive(Default)]
pub struct Mockups {
    files: Mutex<()>,
    /// The engine while it paints a mockup, so skipping can stop it.
    slot: images::Stopper,
    /// The set being painted right now.
    painting: Mutex<Option<String>>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

fn sets_dir(app: &AppHandle, project: &str) -> Result<PathBuf, String> {
    let system = crate::starchart::system_file(app, project)?;
    let dir = system.parent().ok_or("no project folder")?.join("mockups");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn set_dir(app: &AppHandle, project: &str, set: &str) -> Result<PathBuf, String> {
    if !set.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("That isn't a mockup set.".into());
    }
    Ok(sets_dir(app, project)?.join(set))
}

fn read_set(dir: &Path) -> Option<MockupSet> {
    std::fs::read_to_string(dir.join("set.json")).ok().and_then(|t| serde_json::from_str(&t).ok())
}

/// Every set in a project folder (used by the helper's tool server too, to refuse a second open set).
pub fn read_all(dir: &Path) -> Vec<MockupSet> {
    let mut list: Vec<MockupSet> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().filter_map(|e| read_set(&e.path())).collect())
        .unwrap_or_default();
    list.sort_by_key(|s| s.created);
    list
}

/// Picture sizes: smaller sketches in round one, full size after.
fn size(shape: &str, round: usize) -> (u32, u32) {
    match (shape, round) {
        ("wide", 0) => (640, 384),
        ("tall", 0) => (384, 640),
        (_, 0) => (512, 512),
        ("wide", _) => (1024, 576),
        ("tall", _) => (576, 1024),
        _ => (768, 768),
    }
}

fn text(input: &Value, key: &str, max: usize) -> String {
    input[key].as_str().unwrap_or("").trim().chars().take(max).collect()
}

/// Words that put people in a picture. Mockups never show people.
const PEOPLE: &[&str] = &[
    "people", "person", "persons", "crowd", "crowds", "avatar", "avatars", "player", "players", "character", "characters",
    "visitor", "visitors", "shopper", "shoppers", "customer", "customers", "man", "men", "woman", "women", "boy", "boys",
    "girl", "girls", "kid", "kids", "child", "children", "human", "humans", "humanoid", "humanoids", "npc", "npcs", "figure",
    "figures", "astronaut", "astronauts", "pilot", "pilots", "guard", "guards", "soldier", "soldiers", "worker", "workers",
    "vendors", "merchant", "merchants", "villager", "villagers", "tourist", "tourists", "passenger", "passengers", "audience",
    "spectator", "spectators", "someone", "somebody", "pedestrian", "pedestrians", "citizen", "citizens", "staff",
];

/// The first word in a description that would put a person in the picture.
fn mentions_people(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .find(|w| PEOPLE.contains(&w.as_str()))
}

/// Where it will be built, from the call, or guessed from its words.
fn made_in(input: &Value) -> String {
    let given = text(input, "made_in", 20).to_lowercase();
    if ["roblox", "game", "website", "app", "other"].contains(&given.as_str()) {
        return given;
    }
    let all = input.to_string().to_lowercase();
    if all.contains("roblox") { "roblox".into() } else { "other".into() }
}

/// Words the painter turns into writing on the picture (it paints "SPAWN" on a wall when asked for a
/// spawn pad), and what to say instead. An empty swap drops the word.
const WRITING: &[(&str, &str)] = &[
    ("spawn", ""), ("spawns", ""), ("spawning", ""), ("roblox", ""),
    ("sign", "light panel"), ("signs", "light panels"), ("signage", "light panels"),
    ("signpost", "post"), ("signposts", "posts"),
    ("billboard", "glowing panel"), ("billboards", "glowing panels"),
    ("poster", "colored panel"), ("posters", "colored panels"),
    ("banner", "plain banner"), ("banners", "plain banners"),
    ("logo", "symbol"), ("logos", "symbols"),
    ("label", ""), ("labels", ""), ("labeled", "marked"), ("labelled", "marked"),
    ("text", "shapes"), ("lettering", "shapes"), ("letters", "shapes"), ("words", "shapes"), ("writing", "shapes"),
    ("typography", "shapes"), ("caption", ""), ("captions", ""), ("title", ""), ("titles", ""), ("headline", ""), ("headlines", ""),
    ("numbered", "colored"), ("numbers", "stripes"),
    ("screen", "glowing panel"), ("screens", "glowing panels"), ("monitor", "glowing panel"), ("monitors", "glowing panels"),
    ("display", "glowing panel"), ("displays", "glowing panels"),
    ("menu", "panel"), ("menus", "panels"),
    ("scoreboard", "glowing board"), ("scoreboards", "glowing boards"), ("leaderboard", "glowing board"), ("leaderboards", "glowing boards"),
    ("marquee", "light strip"), ("exit", ""), ("exits", "doorways"),
    // Shop fronts get name boards; market stalls under awnings paint clean.
    ("shop", "stall"), ("shops", "stalls"), ("store", "stall"), ("stores", "stalls"),
    ("storefront", "awning"), ("storefronts", "awnings"), ("shopfront", "awning"), ("shopfronts", "awnings"),
];

/// The description with every word that invites writing swapped out.
fn no_writing(prompt: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for token in prompt.split_whitespace() {
        let start = token.find(|c: char| c.is_alphanumeric()).unwrap_or(token.len());
        let end = token.rfind(|c: char| c.is_alphanumeric()).map(|i| i + 1).unwrap_or(start);
        let (lead, core, tail) = (&token[..start], &token[start..end.max(start)], &token[end.max(start)..]);
        let core = core.to_lowercase();
        match WRITING.iter().find(|(word, _)| *word == core) {
            Some((_, swap)) if swap.is_empty() => {
                if !(lead.is_empty() && tail.is_empty()) {
                    out.push(format!("{lead}{tail}"));
                }
            }
            Some((_, swap)) => out.push(format!("{lead}{swap}{tail}")),
            None => out.push(format!("{lead}{core}{tail}")),
        }
    }
    let text = out.join(" ");
    // Tidy what dropped words leave behind: " ," and doubled spaces.
    text.replace(" ,", ",").replace(" .", ".").replace(",,", ",").replace(",.", ".")
}

/// The painter's description: the picture as it would really look where it's built, never photo-real,
/// never with people in it, and never with writing on it.
fn styled(made_in: &str, prompt: &str) -> String {
    let p = no_writing(prompt.trim().trim_end_matches('.'));
    match made_in {
        "roblox" => format!(
            "A blocky 3D game level made of simple plastic parts: {p}. Blocks, wedges and cylinders with smooth plastic and glowing materials, flat clean colors, low detail, soft lighting. Every \
             sign is a blank solid-color panel. Empty, nobody around."
        ),
        "game" => format!(
            "A level being built in a game editor, seen before anyone joins: {p}. Game-ready low-poly art, simple chunky shapes, clean bright colors, \
             simple textures, soft lighting. Every sign is a blank solid-color panel. Empty, nobody around."
        ),
        "website" => format!(
            "Website design mockup, a full browser page: {p}. Clean flat UI, simple shapes and illustrations, plain gray bars \
             in place of any writing."
        ),
        "app" => format!(
            "Mobile app screen design mockup: {p}. Clean flat UI, simple icons and illustrations, plain gray bars in place \
             of any writing."
        ),
        _ => format!(
            "{p}. Stylized digital illustration, not a photo, simple clean shapes. Every sign is a blank solid-color panel. \
             Empty, nobody around."
        ),
    }
}

/// Check a design_mockups call (the tool server runs this before Arcmin sees the call).
pub fn check(input: &Value) -> Result<(), String> {
    if text(input, "subject", 80).is_empty() {
        return Err("Say what the mockups are of, in a few words (the subject).".into());
    }
    let options = input["options"].as_array().ok_or("Give 10 options.")?;
    if options.len() != ROUNDS[0] {
        return Err(format!("Give exactly {} options, each a clearly different direction. You gave {}.", ROUNDS[0], options.len()));
    }
    if options.iter().any(|o| text(o, "prompt", 1200).is_empty()) {
        return Err("Every option needs a prompt: a full description of the picture.".into());
    }
    for (i, o) in options.iter().enumerate() {
        if let Some(word) = mentions_people(&text(o, "prompt", 1200)) {
            return Err(format!(
                "Option {} mentions \"{word}\". Mockups never show people: describe the place or thing empty, with nobody \
                 in it (for example \"spawn pad\", not \"player spawn pad\"). Send all 10 again.",
                i + 1
            ));
        }
    }
    Ok(())
}

impl Mockups {
    fn save(&self, app: &AppHandle, set: &MockupSet) {
        let Ok(dir) = set_dir(app, &set.project, &set.id) else { return };
        {
            let Ok(_g) = self.files.lock() else { return };
            let _ = std::fs::create_dir_all(&dir);
            if let Ok(text) = serde_json::to_string_pretty(set) {
                let _ = std::fs::write(dir.join("set.json"), text);
            }
        }
        let _ = app.emit("mockups", json!({ "project": set.project, "set": set }));
    }

    /// Change a set: read, change and write happen under one lock, so changes made at the same
    /// time (a picture finishing while its check comes back) never undo each other.
    fn update(&self, app: &AppHandle, project: &str, set: &str, f: impl FnOnce(&mut MockupSet)) -> Option<MockupSet> {
        let dir = set_dir(app, project, set).ok()?;
        let s = {
            let _g = self.files.lock().ok()?;
            let mut s = read_set(&dir)?;
            f(&mut s);
            let text = serde_json::to_string_pretty(&s).ok()?;
            std::fs::write(dir.join("set.json"), text).ok()?;
            s
        };
        let _ = app.emit("mockups", json!({ "project": s.project, "set": s }));
        Some(s)
    }

    pub fn list(&self, app: &AppHandle, project: &str) -> Result<Vec<MockupSet>, String> {
        let _g = self.files.lock().map_err(|_| "busy")?;
        Ok(read_all(&sets_dir(app, project)?))
    }

    /// A helper started Design Mockups: paint round one.
    pub fn start(&self, app: &AppHandle, project: &str, helper: &str, helper_name: &str, input: &Value) {
        if check(input).is_err() {
            return;
        }
        let shape = match text(input, "shape", 10).as_str() {
            "wide" => "wide",
            "tall" => "tall",
            _ => "square",
        };
        let shots = input["options"]
            .as_array()
            .map(|a| {
                a.iter()
                    .enumerate()
                    .map(|(i, o)| {
                        let label = text(o, "label", 40);
                        Shot {
                            label: if label.is_empty() { format!("Option {}", i + 1) } else { label },
                            prompt: text(o, "prompt", 1200),
                            state: "waiting".into(),
                            path: String::new(),
                            tries: 0,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let set = MockupSet {
            id: format!("m{:x}", nanos()),
            project: project.to_string(),
            helper: helper.to_string(),
            helper_name: helper_name.to_string(),
            subject: text(input, "subject", 80),
            brief: text(input, "brief", 600),
            made_in: made_in(input),
            shape: shape.into(),
            created: now(),
            rounds: vec![Round { shots, pick: None }],
            state: if images::is_ready(app) { "painting".into() } else { "needs_setup".into() },
            final_path: None,
            problem: None,
        };
        self.save(app, &set);
        if set.state == "painting" {
            paint_round(app, project, &set.id);
        }
    }

    /// Paint a set that was waiting for Image Studio to be downloaded.
    pub fn resume(&self, app: &AppHandle, project: &str, set: &str) -> Result<(), String> {
        if !images::is_ready(app) {
            return Err("Image Studio needs its one-time download first.".into());
        }
        self.update(app, project, set, |s| {
            if s.state == "needs_setup" {
                s.state = "painting".into();
            }
        })
        .ok_or("That mockup set is gone.")?;
        paint_round(app, project, set);
        Ok(())
    }

    /// The user picked a picture in the current round.
    pub fn pick(&self, app: &AppHandle, project: &str, set: &str, index: usize) -> Result<(), String> {
        let s = self
            .update(app, project, set, |s| {
                if s.state != "picking" {
                    return;
                }
                let round = s.rounds.len() - 1;
                if let Some(r) = s.rounds.last_mut() {
                    if index < r.shots.len() && r.shots[index].state == "done" {
                        r.pick = Some(index);
                        s.state = if round + 1 < ROUNDS.len() { "thinking".into() } else { "done".into() };
                    }
                }
            })
            .ok_or("That mockup set is gone.")?;
        match s.state.as_str() {
            "thinking" => {
                let app = app.clone();
                let (project, set) = (project.to_string(), set.to_string());
                std::thread::spawn(move || next_round(&app, &project, &set));
                Ok(())
            }
            "done" => finish(app, &s),
            _ => Err("Pick one of the finished pictures.".into()),
        }
    }

    /// The user would rather skip the mockups: the helper goes ahead on its own judgment.
    pub fn skip(&self, app: &AppHandle, project: &str, set: &str) -> Result<(), String> {
        let s = self
            .update(app, project, set, |s| {
                if s.open() {
                    s.state = "skipped".into();
                }
            })
            .ok_or("That mockup set is gone.")?;
        if self.painting.lock().ok().and_then(|p| p.clone()).as_deref() == Some(set) {
            self.slot.stop();
        }
        let text = format!(
            "The user skipped the Design Mockups for \"{}\". Go ahead and design it with your own judgment.",
            s.subject
        );
        app.state::<crate::helpers::Helpers>().send_from_arcmin(app, project, &s.helper, &text, "You skipped the mockups")
    }
}

/// Paint every picture still waiting in the set's latest round, one at a time, in the background.
fn paint_round(app: &AppHandle, project: &str, set: &str) {
    let (app, project, set) = (app.clone(), project.to_string(), set.to_string());
    std::thread::spawn(move || {
        let mockups = app.state::<Mockups>();
        loop {
            let Ok(dir) = set_dir(&app, &project, &set) else { return };
            let Some(s) = read_set(&dir) else { return };
            if s.state != "painting" {
                return;
            }
            let round = s.rounds.len() - 1;
            let Some(index) = s.rounds[round].shots.iter().position(|shot| shot.state == "waiting") else {
                // A check still out may send a picture back to be painted again.
                if s.rounds[round].shots.iter().any(|shot| shot.state == "checking") {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    continue;
                }
                mockups.update(&app, &project, &set, |s| {
                    let r = s.rounds.last().map(|r| r.shots.iter().filter(|x| x.state == "done").count()).unwrap_or(0);
                    if r == 0 {
                        s.state = "skipped".into();
                        s.problem = Some("None of the pictures could be painted.".into());
                    } else {
                        s.state = "picking".into();
                    }
                });
                return;
            };
            let shot = s.rounds[round].shots[index].clone();
            mockups.update(&app, &project, &set, |s| {
                if let Some(x) = s.rounds.last_mut().and_then(|r| r.shots.get_mut(index)) {
                    x.state = "painting".into();
                }
            });
            let (width, height) = size(&s.shape, round);
            let out = dir.join(format!("r{}-{}.png", round + 1, index + 1));
            let job = Paint { prompt: styled(&s.made_in, &shot.prompt), width, height, seed: images::random_seed(), out: out.clone(), preview: None };
            if let Ok(mut p) = mockups.painting.lock() {
                *p = Some(set.clone());
            }
            let result = images::paint(&app, &job, &mockups.slot, Arc::new(|_: Out| {}));
            if let Ok(mut p) = mockups.painting.lock() {
                *p = None;
            }
            let failed = result.as_ref().err().cloned();
            let painted = out.exists();
            mockups.update(&app, &project, &set, |s| {
                if let Some(x) = s.rounds.last_mut().and_then(|r| r.shots.get_mut(index)) {
                    if painted {
                        x.state = "checking".into();
                        x.path = out.to_string_lossy().into_owned();
                        x.tries += 1;
                    } else {
                        x.state = "failed".into();
                    }
                }
                if let Some(text) = failed.filter(|t| !t.is_empty()) {
                    s.problem = Some(text);
                }
            });
            if painted {
                // Checked while the next picture paints.
                let (app, project, set, out) = (app.clone(), project.clone(), set.clone(), out.clone());
                std::thread::spawn(move || {
                    let clean = picture_is_clean(&app, &out);
                    app.state::<Mockups>().update(&app, &project, &set, |s| {
                        if let Some(x) = s.rounds.get_mut(round).and_then(|r| r.shots.get_mut(index)) {
                            if x.state != "checking" {
                                return;
                            }
                            if clean || x.tries >= TRIES {
                                x.state = "done".into();
                            } else {
                                let _ = std::fs::remove_file(&out);
                                x.state = "waiting".into();
                                x.path.clear();
                            }
                        }
                    });
                });
            }
        }
    });
}

/// Write the next round's descriptions from the user's pick, then paint them.
fn next_round(app: &AppHandle, project: &str, set: &str) {
    let mockups = app.state::<Mockups>();
    let Some(s) = set_dir(app, project, set).ok().and_then(|d| read_set(&d)) else { return };
    let round = s.rounds.len();
    let Some(picked) = s.rounds.last().and_then(|r| r.pick.and_then(|i| r.shots.get(i).cloned())) else { return };
    let count = ROUNDS[round];
    let shots = write_takes(app, &s, &picked, round, count).into_iter().map(|(label, prompt)| Shot { label, prompt, state: "waiting".into(), path: String::new(), tries: 0 }).collect();
    mockups.update(app, project, set, |s| {
        s.rounds.push(Round { shots, pick: None });
        s.state = "painting".into();
    });
    paint_round(app, project, set);
}

/// The deeper takes on the user's pick: Claude writes them; if it can't, Arcmin varies the
/// picked description itself.
fn write_takes(app: &AppHandle, s: &MockupSet, picked: &Shot, round: usize, count: usize) -> Vec<(String, String)> {
    let what = if round == 1 {
        "Go deeper on this exact direction: keep its style, palette, materials and mood, and show the subject in more depth. \
         Each take shows something different: a wide establishing view, a closer view of its most important part, \
         an inside or detail view, and a view from another angle or time of day."
    } else {
        "Make the two most polished, final versions of this exact design: same style, palette and layout, with richer detail, \
         cleaner shapes and stronger lighting. The two should differ only in one clear way (for example camera angle or color accents), \
         so the user can choose."
    };
    let ask = format!(
        "You write descriptions for an image generator (FLUX) for design mockups.\n\
         Subject: {subject}\nAbout it: {brief}\n\
         The user picked this mockup: \"{prompt}\"\n\n{what}\n\n\
         Write exactly {count} descriptions. Each is one paragraph under 80 words describing the picture itself \
         (not a UI around it, unless the subject is a UI): the subject's shapes, colors, materials, layout, lighting, \
         mood and camera. Leave out art style and rendering words; they're added later. Never put people, avatars, \
         players, characters or crowds in it, and no writing of any kind (no signs with words, labels, logos or \
         numbers): the place or thing is empty, with nobody around. Reply with only {count} lines, each formatted as \
         Label | description, where Label is 2 to 4 words. No numbering, no other text.",
        subject = s.subject,
        brief = if s.brief.is_empty() { "(no more detail)" } else { &s.brief },
        prompt = picked.prompt,
    );
    let mut takes = ask_claude(app, &ask)
        .map(|reply| {
            reply
                .lines()
                .filter_map(|l| {
                    let (label, prompt) = l.split_once('|')?;
                    let label = label.trim().trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-' || c == ' ').trim();
                    let prompt = prompt.trim();
                    (!label.is_empty() && prompt.len() > 20 && mentions_people(prompt).is_none())
                        .then(|| (label.chars().take(40).collect(), prompt.chars().take(1200).collect()))
                })
                .collect::<Vec<(String, String)>>()
        })
        .unwrap_or_default();
    takes.truncate(count);
    let fallback: [(&str, &str); 4] = if round == 1 {
        [
            ("Wide view", "wide establishing view, the whole subject in its setting"),
            ("Close look", "closer view of its most important part, rich detail"),
            ("Inside", "inside view, interior detail"),
            ("New angle", "seen from a low dramatic angle, different time of day"),
        ]
    } else {
        [
            ("Final A", "polished final render, crisp detail, strong lighting"),
            ("Final B", "polished final render from a slightly different angle, crisp detail, strong lighting"),
            ("", ""),
            ("", ""),
        ]
    };
    for (label, extra) in fallback.iter().skip(takes.len()).take(count - takes.len().min(count)) {
        takes.push((label.to_string(), format!("{}, {extra}", picked.prompt)));
    }
    takes
}

fn ask_claude(app: &AppHandle, ask: &str) -> Option<String> {
    let profile = app.state::<Profiles>().current(app)?;
    let mut cmd = Command::new(crate::kepler::claude_program());
    if let Some(claude) = profiles::claude_dir(app, &profile) {
        cmd.env("CLAUDE_CONFIG_DIR", claude);
    }
    let work = profiles::profile_dir(app, &profile.id).ok()?.join("images").join("work");
    let _ = std::fs::create_dir_all(&work);
    // The request goes first: the tool list after it takes every word that follows.
    cmd.arg("-p").arg(ask);
    cmd.args(["--model", "haiku", "--output-format", "text", "--strict-mcp-config", "--disallowedTools", "Bash", "PowerShell", "Write", "Edit", "Read", "Glob", "Grep", "WebSearch", "WebFetch"]);
    cmd.current_dir(work).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    profiles::no_window(&mut cmd);
    let out = cmd.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// Most times one picture is painted before it's kept as it is.
const TRIES: u32 = 3;

/// Does the picture keep to the rules: no writing and no people? Claude Haiku looks (about two
/// seconds and a thousand tokens a picture). If it can't be asked, the picture counts as clean.
fn picture_is_clean(app: &AppHandle, path: &Path) -> bool {
    use std::io::{Read as _, Write as _};
    const ASK: &str = "Look closely at this picture of a 3D game scene, including signs, panels, screens, posters and \
         small details. Answer with exactly one word: TEXT if any letters, words, numbers or letter-like marks appear \
         anywhere; PEOPLE if any person, face, body or human figure appears anywhere (including on posters or screens); \
         otherwise CLEAN.";
    let Ok(bytes) = std::fs::read(path) else { return true };
    let Some(profile) = app.state::<Profiles>().current(app) else { return true };
    let mut cmd = Command::new(crate::kepler::claude_program());
    if let Some(claude) = profiles::claude_dir(app, &profile) {
        cmd.env("CLAUDE_CONFIG_DIR", claude);
    }
    let Ok(work) = profiles::profile_dir(app, &profile.id).map(|d| d.join("images").join("work")) else { return true };
    let _ = std::fs::create_dir_all(&work);
    cmd.args(["-p", "--model", "haiku", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]);
    cmd.args(["--system-prompt", "You check pictures. Answer with one word.", "--tools", "", "--strict-mcp-config"]);
    cmd.args(["--setting-sources", "", "--no-session-persistence"]);
    cmd.current_dir(work).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    profiles::no_window(&mut cmd);
    let Ok(mut child) = cmd.spawn() else { return true };
    let message = json!({
        "type": "user",
        "message": { "role": "user", "content": [
            { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(&bytes) } },
            { "type": "text", "text": ASK },
        ] },
    });
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{message}");
    }
    // Read the answer on its own thread, so a stuck check can be given up on.
    let mut stdout = child.stdout.take();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(out) = stdout.as_mut() {
            let _ = out.read_to_string(&mut text);
        }
        let _ = tx.send(text);
    });
    let answer = rx.recv_timeout(std::time::Duration::from_secs(45)).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    let verdict = answer
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|j| j["type"] == "result")
        .and_then(|j| j["result"].as_str().map(|t| t.trim().to_uppercase()));
    match verdict {
        Some(v) => !(v.starts_with("TEXT") || v.starts_with("PEOPLE")),
        None => true,
    }
}

fn slug(text: &str) -> String {
    let s: String = text
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() { "mockup".into() } else { s.chars().take(40).collect() }
}

/// The final pick: copy the chosen pictures into the project folder and hand them to the helper.
fn finish(app: &AppHandle, s: &MockupSet) -> Result<(), String> {
    let project = app.state::<crate::projects::Projects>().get(app, &s.project)?;
    let folder = PathBuf::from(project.folder.ok_or("This project has no folder.")?);
    let rel = format!("mockups/{}", slug(&s.subject));
    let dir = folder.join("mockups").join(slug(&s.subject));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let names = ["direction.png", "detail.png", "final.png"];
    let mut final_prompt = String::new();
    for (i, round) in s.rounds.iter().enumerate() {
        if let Some(shot) = round.pick.and_then(|p| round.shots.get(p)) {
            let _ = std::fs::copy(&shot.path, dir.join(names[i.min(2)]));
            final_prompt = shot.prompt.clone();
        }
    }
    let final_path = dir.join("final.png");
    let mockups = app.state::<Mockups>();
    mockups.update(app, &s.project, &s.id, |set| set.final_path = Some(final_path.to_string_lossy().into_owned()));
    let text = format!(
        "Design Mockups are done for \"{subject}\". The user's final pick is saved in the project at {rel}/final.png \
         (their earlier picks are beside it: direction.png and detail.png). It was painted from this description: \
         \"{final_prompt}\"\n\nOpen {rel}/final.png with Read to see it, and use it as your visual reference for {subject}: \
         match its shapes, layout, colors, materials, lighting and mood as closely as the platform allows. Go ahead and build it now.",
        subject = s.subject
    );
    app.state::<crate::helpers::Helpers>().send_from_arcmin(app, &s.project, &s.helper, &text, &format!("You picked the final mockup for {}", s.subject))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_words_are_swapped_out() {
        assert_eq!(
            no_writing("A glowing spawn pad, neon signs and holographic billboards."),
            "a glowing pad, neon light panels and holographic glowing panels."
        );
        assert_eq!(no_writing("Lobby for a Roblox game: exit doors, spawn."), "lobby for a game: doors.");
        assert_eq!(no_writing("Consoles with screens showing text"), "consoles with glowing panels showing shapes");
        assert_eq!(no_writing("A plaza with shops and a storefront."), "a plaza with stalls and a awning.");
    }

    #[test]
    fn people_words_are_found() {
        assert_eq!(mentions_people("crowds of stylized avatars"), Some("crowds".into()));
        assert_eq!(mentions_people("a player's spawn pad"), Some("player".into()));
        assert_eq!(mentions_people("an empty hall with a mantle"), None);
    }
}
