//! Design Mockups: before a helper builds something people will see, it offers 2 directions. The
//! user picks one, which becomes their favorite; two more rounds each show 2 fine-tuned versions
//! beside the favorite, and the user keeps it or switches. They can settle on the favorite early,
//! skip, or say they don't like any (then the helper asks why before trying again). The favorite is
//! copied into the project folder and handed back to the helper as its visual reference.
//!
//! Screens (menus, websites, apps, icons) are drawn by Claude as real layouts (drawing.rs). Places
//! and objects are painted by Image Studio, and later rounds start from the favorite's picture.
//!
//! Sets live in the project's Arcmin folder: projects/<id>/mockups/<set>/set.json, beside the
//! pictures. The helper writes round one's descriptions; Arcmin writes the later rounds with
//! Claude, so the user never waits on the helper between rounds.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::drawing;
use crate::images::{self, Out, Paint};

/// How many pictures each round has.
pub const ROUNDS: [usize; 3] = [2, 2, 2];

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
    /// The picture picked this round (none if the user kept the favorite they had).
    pub pick: Option<usize>,
}

/// Where the user's favorite is: which round, and which picture in it.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Favorite {
    pub round: usize,
    pub shot: usize,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct MockupSet {
    pub id: String,
    pub project: String,
    pub helper: String,
    pub helper_name: String,
    pub subject: String,
    pub brief: String,
    /// Where it will be built ("roblox", "game", "website", "app", "software" or "other"), which sets the art style.
    #[serde(default)]
    pub made_in: String,
    /// "screen" (drawn as a real layout) or "scene" (painted).
    #[serde(default = "scene")]
    pub kind: String,
    /// What the helper found out about similar projects that are out now.
    #[serde(default)]
    pub research: String,
    /// Pictures to look at while drawing (ones the user shared), copied beside the set.
    #[serde(default)]
    pub references: Vec<String>,
    /// "square", "wide" or "tall".
    pub shape: String,
    pub created: u64,
    pub rounds: Vec<Round>,
    /// "needs_setup" (Image Studio isn't downloaded), "painting", "picking", "thinking" (writing
    /// the next round), "done", "skipped" or "rejected" (the user liked none of them).
    pub state: String,
    #[serde(default)]
    pub favorite: Option<Favorite>,
    /// The final picture, in the project folder.
    #[serde(default)]
    pub final_path: Option<String>,
    #[serde(default)]
    pub problem: Option<String>,
}

fn scene() -> String {
    "scene".into()
}

impl MockupSet {
    pub fn open(&self) -> bool {
        !matches!(self.state.as_str(), "done" | "skipped" | "rejected")
    }

    fn drawn(&self) -> bool {
        self.kind == "screen"
    }

    /// The user's favorite so far. Sets from before favorites were kept use the last pick.
    fn favorite(&self) -> Option<Favorite> {
        self.favorite.or_else(|| {
            self.rounds.iter().enumerate().rev().find_map(|(round, r)| r.pick.map(|shot| Favorite { round, shot }))
        })
    }

    fn favorite_shot(&self) -> Option<&Shot> {
        self.favorite().and_then(|f| self.rounds.get(f.round)?.shots.get(f.shot))
    }

    /// Answer the round on screen: a picture from it, or None to keep the favorite.
    fn answer(&mut self, index: Option<usize>) -> bool {
        if self.state != "picking" || self.rounds.is_empty() {
            return false;
        }
        let round = self.rounds.len() - 1;
        let before = self.favorite();
        match index {
            Some(shot) if self.rounds[round].shots.get(shot).is_some_and(|s| s.state == "done") => {
                self.rounds[round].pick = Some(shot);
                self.favorite = Some(Favorite { round, shot });
            }
            None if before.is_some() => self.favorite = before,
            _ => return false,
        }
        self.state = if round + 1 < ROUNDS.len() { "thinking".into() } else { "done".into() };
        true
    }
}

/// The page a drawn picture was photographed from.
fn page_of(shot: &Shot) -> PathBuf {
    Path::new(&shot.path).with_extension("html")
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

/// Painted picture sizes.
fn size(shape: &str) -> (u32, u32) {
    match shape {
        "wide" => (1024, 576),
        "tall" => (576, 1024),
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
    if ["roblox", "game", "website", "app", "software", "other"].contains(&given.as_str()) {
        return given;
    }
    let all = input.to_string().to_lowercase();
    if all.contains("roblox") { "roblox".into() } else { "other".into() }
}

/// Is it a screen to draw or a scene to paint? Websites, apps and software are always screens.
fn kind(input: &Value) -> &'static str {
    if matches!(made_in(input).as_str(), "website" | "app" | "software") || text(input, "kind", 10) == "screen" { "screen" } else { "scene" }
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

/// The painter's description: the picture as it would really look where it's built, plain and
/// buildable, never with people in it, and never with writing on it. Only says what to show: the
/// painter adds whatever is named, even after "no".
fn styled(made_in: &str, prompt: &str) -> String {
    let p = no_writing(prompt.trim().trim_end_matches('.'));
    match made_in {
        "roblox" | "game" => format!(
            "Simple toy-like low-poly 3D world for a casual game, made of large plain boxes, cylinders and wedges in solid \
             matte colors, smooth untextured surfaces, thin soft shadows, bright midday light, seen at eye level from a \
             short distance: {p}. Every sign is a blank solid-color panel. Empty, nobody around."
        ),
        _ => format!(
            "Flat hand-made illustration in clean solid color shapes with one shade of shadow: {p}. Every sign is a blank \
             solid-color panel. Empty, nobody around."
        ),
    }
}

/// Check a design_mockups call (the tool server runs this before Arcmin sees the call).
pub fn check(input: &Value) -> Result<(), String> {
    if text(input, "subject", 80).is_empty() {
        return Err("Say what the mockups are of, in a few words (the subject).".into());
    }
    if text(input, "research", 3000).len() < 150 {
        return Err("Look first, then design. Find at least 3 real, popular, current products like this one (and read \
                    design/research.md if it's there), then put what you found in research: their names and the \
                    layouts, shapes, colors and lettering they share."
            .into());
    }
    let options = input["options"].as_array().ok_or("Give 2 options.")?;
    if options.len() != ROUNDS[0] {
        return Err(format!("Give exactly {} options: your two best, clearly different. You gave {}.", ROUNDS[0], options.len()));
    }
    if options.iter().any(|o| text(o, "prompt", 1200).is_empty()) {
        return Err("Every option needs a prompt: a full description of the picture.".into());
    }
    if kind(input) == "screen" {
        if drawing::browser().is_none() {
            return Err("This computer has no Microsoft Edge or Google Chrome to show drawn mockups with. Go ahead without mockups.".into());
        }
    } else {
        if !images::SUPPORTED {
            return Err("This computer can't paint places or objects yet, only screens. Go ahead without mockups.".into());
        }
        for (i, o) in options.iter().enumerate() {
            if let Some(word) = mentions_people(&text(o, "prompt", 1200)) {
                return Err(format!(
                    "Option {} mentions \"{word}\". Painted mockups never show people: describe the place or object empty, with \
                     nobody in it (for example \"spawn pad\", not \"player spawn pad\"). Send both again.",
                    i + 1
                ));
            }
        }
    }
    for path in references(input) {
        if !path.is_absolute() || !path.is_file() || drawing::picture_block(&path).is_none() {
            return Err(format!("The reference picture {} can't be opened. Give full paths to PNG, JPG or WebP files.", path.display()));
        }
    }
    Ok(())
}

/// The pictures the helper wants looked at while drawing.
fn references(input: &Value) -> Vec<PathBuf> {
    input["references"].as_array().map(|a| a.iter().filter_map(Value::as_str).take(4).map(PathBuf::from).collect()).unwrap_or_default()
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
        let (kind, made_in) = (kind(input), made_in(input));
        let shape = match text(input, "shape", 10).as_str() {
            "wide" => "wide",
            "tall" => "tall",
            "" if made_in == "app" => "tall",
            "" if kind == "screen" => "wide",
            _ => "square",
        };
        let id = format!("m{:x}", nanos());
        // Kept beside the set, so later rounds can look at them even if the originals move.
        let references = match set_dir(app, project, &id) {
            Ok(dir) if std::fs::create_dir_all(&dir).is_ok() => references(input)
                .iter()
                .enumerate()
                .filter_map(|(i, from)| {
                    let to = dir.join(format!("reference-{}.{}", i + 1, from.extension()?.to_str()?.to_lowercase()));
                    std::fs::copy(from, &to).ok()?;
                    Some(to.to_string_lossy().into_owned())
                })
                .collect(),
            _ => Vec::new(),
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
            id,
            project: project.to_string(),
            helper: helper.to_string(),
            helper_name: helper_name.to_string(),
            subject: text(input, "subject", 80),
            brief: text(input, "brief", 1500),
            made_in,
            kind: kind.into(),
            research: text(input, "research", 3000),
            references,
            shape: shape.into(),
            created: now(),
            rounds: vec![Round { shots, pick: None }],
            state: if kind == "screen" || images::is_ready(app) { "painting".into() } else { "needs_setup".into() },
            favorite: None,
            final_path: None,
            problem: None,
        };
        self.save(app, &set);
        if set.state == "painting" {
            make_round(app, &set);
        }
    }

    /// Paint a set that was waiting for Image Studio to be downloaded.
    pub fn resume(&self, app: &AppHandle, project: &str, set: &str) -> Result<(), String> {
        if !images::is_ready(app) {
            return Err("Image Studio needs its one-time download first.".into());
        }
        let mut waiting = false;
        let s = self
            .update(app, project, set, |s| {
                if s.state == "needs_setup" {
                    s.state = "painting".into();
                    waiting = true;
                }
            })
            .ok_or("That mockup set is gone.")?;
        if waiting {
            make_round(app, &s);
        }
        Ok(())
    }

    /// The user answered the round: one of its pictures, or None to keep the favorite they had.
    pub fn pick(&self, app: &AppHandle, project: &str, set: &str, index: Option<usize>) -> Result<(), String> {
        let mut answered = false;
        let s = self.update(app, project, set, |s| answered = s.answer(index)).ok_or("That mockup set is gone.")?;
        if !answered {
            return Err("Pick one of the finished pictures.".into());
        }
        if s.state == "done" {
            return finish(app, &s);
        }
        let app = app.clone();
        std::thread::spawn(move || next_round(&app, &s.project, &s.id));
        Ok(())
    }

    /// The user already loves their favorite: use it now, without the rounds that are left.
    pub fn use_favorite(&self, app: &AppHandle, project: &str, set: &str) -> Result<(), String> {
        let mut settled = false;
        let s = self
            .update(app, project, set, |s| {
                if s.open() && s.favorite().is_some() {
                    s.favorite = s.favorite();
                    s.state = "done".into();
                    settled = true;
                }
            })
            .ok_or("That mockup set is gone.")?;
        if !settled {
            return Err("Pick a favorite first.".into());
        }
        self.stop_painting(set);
        finish(app, &s)
    }

    /// The user likes none of them: the helper finds out why before making new ones.
    pub fn reject(&self, app: &AppHandle, project: &str, set: &str) -> Result<(), String> {
        let mut rejected = false;
        let s = self
            .update(app, project, set, |s| {
                if s.open() {
                    s.state = "rejected".into();
                    rejected = true;
                }
            })
            .ok_or("That mockup set is gone.")?;
        if !rejected {
            return Ok(());
        }
        self.stop_painting(set);
        app.state::<crate::helpers::Helpers>().send_from_arcmin(app, project, &s.helper, &rejected_text(&s), "You didn't like any of the mockups")
    }

    /// Stop the painter if it's working on this set. (Drawings notice by themselves.)
    fn stop_painting(&self, set: &str) {
        if self.painting.lock().ok().and_then(|p| p.clone()).as_deref() == Some(set) {
            self.slot.stop();
        }
    }

    /// The user would rather skip the mockups: the helper goes ahead on its own judgment.
    pub fn skip(&self, app: &AppHandle, project: &str, set: &str) -> Result<(), String> {
        let mut skipped = false;
        let s = self
            .update(app, project, set, |s| {
                if s.open() {
                    s.state = "skipped".into();
                    skipped = true;
                }
            })
            .ok_or("That mockup set is gone.")?;
        if !skipped {
            return Ok(());
        }
        self.stop_painting(set);
        let text = format!(
            "The user skipped the Design Mockups for \"{}\". Go ahead and design it with your own judgment.",
            s.subject
        );
        app.state::<crate::helpers::Helpers>().send_from_arcmin(app, project, &s.helper, &text, "You skipped the mockups")
    }
}

/// What the helper hears when the user likes none of the mockups.
fn rejected_text(s: &MockupSet) -> String {
    let mut seen = String::new();
    for shot in s.rounds.iter().flat_map(|r| &r.shots).filter(|x| x.state == "done") {
        seen.push_str(&format!("\n- {}: {}", shot.label, shot.prompt));
    }
    let closest = match s.favorite_shot() {
        Some(f) => format!("\nThe closest so far was \"{}\", but it isn't right either.", f.label),
        None => String::new(),
    };
    format!(
        "The user looked at the Design Mockups for \"{subject}\" and doesn't like any of them. They saw:{seen}{closest}\n\n\
         Don't start new mockups yet, and don't build the look. First find out why: ask one short question with a \
         <choices multi> block whose answers fit these pictures (for example the colors, the shapes, too busy, too plain, \
         the lettering, the wrong mood, not like the games or sites they had in mind). Then, if you need it, ask one more to \
         pin down what they want instead, and invite them to paste a picture of something they like. When you know, start \
         new mockups that clearly answer what they said.",
        subject = s.subject
    )
}

/// Make the pictures of the set's latest round, in the background.
fn make_round(app: &AppHandle, s: &MockupSet) {
    if s.drawn() {
        draw_round(app, &s.project, &s.id);
    } else {
        paint_round(app, &s.project, &s.id);
    }
}

/// The round's pictures are all finished: it's the user's turn. If none came out, a later round
/// still offers the favorite; a first round is dropped and the helper told, so nobody waits for
/// nothing.
fn round_ready(app: &AppHandle, project: &str, set: &str) {
    let mut failed = false;
    let s = app.state::<Mockups>().update(app, project, set, |s| {
        if s.state != "painting" {
            return;
        }
        let any = s.rounds.last().is_some_and(|r| r.shots.iter().any(|x| x.state == "done"));
        if any || s.favorite().is_some() {
            s.state = "picking".into();
        } else {
            s.state = "skipped".into();
            failed = true;
        }
    });
    if let Some(s) = s.filter(|_| failed) {
        let why = s.problem.clone().unwrap_or_default();
        let text = format!(
            "The Design Mockups for \"{}\" couldn't be made. {why}\nTell the user in one short line, and ask with a choices block \
             whether to try the mockups again or go ahead without them.",
            s.subject
        );
        let note = format!("The mockups for {} couldn't be made. {why}", s.subject);
        let _ = app.state::<crate::helpers::Helpers>().send_from_arcmin(app, project, &s.helper, &text, note.trim());
    }
}

/// What the artist is asked for: one picture of the set's latest round.
fn drawing_request(s: &MockupSet, shot: &Shot, page: Option<&str>) -> String {
    let (width, height) = drawing::size(&s.shape);
    let phone = if s.shape == "tall" { " (a phone screen drawn large: make everything about 1.35 times its usual size)" } else { "" };
    let mut ask = format!(
        "Size: {width} x {height} px{phone}.\nSubject: {}\nAbout it: {}\n\nWhat similar projects that are out now look like:\n{}\n\n{}\n",
        s.subject,
        if s.brief.is_empty() { "(no more detail)" } else { &s.brief },
        s.research,
        drawing::knowledge(&s.made_in)
    );
    if !s.references.is_empty() {
        ask.push_str(
            "\nThe pictures above are what the user likes or competes with. Match how they feel: their layout habits, shapes, \
             outlines, colors and lettering. Make it this project's own: don't copy their names, logos or exact artwork.\n",
        );
    }
    match page {
        Some(page) => ask.push_str(&format!(
            "\nThe user picked the design below as their favorite. Make a fine-tuned version of it with this change: {}\nKeep \
             everything else that makes it what it is, so it's clearly the same design, improved. Reply with the whole new page.\n\n{page}",
            shot.prompt
        )),
        None => ask.push_str(&format!("\nDraw this direction, \"{}\": {}", shot.label, shot.prompt)),
    }
    ask
}

/// Draw the latest round's pictures, both at once.
fn draw_round(app: &AppHandle, project: &str, set: &str) {
    let (app, project, set) = (app.clone(), project.to_string(), set.to_string());
    std::thread::spawn(move || {
        let mockups = app.state::<Mockups>();
        let Some(s) = mockups.update(&app, &project, &set, |s| {
            if let Some(r) = s.rounds.last_mut() {
                r.shots.iter_mut().for_each(|x| x.state = "painting".into());
            }
        }) else {
            return;
        };
        let round = s.rounds.len() - 1;
        let page = (round > 0).then(|| s.favorite_shot().and_then(|f| std::fs::read_to_string(page_of(f)).ok())).flatten();
        std::thread::scope(|scope| {
            for index in 0..s.rounds[round].shots.len() {
                let (app, s, page) = (&app, &s, page.as_deref());
                scope.spawn(move || {
                    let result = draw_shot(app, s, round, index, page);
                    app.state::<Mockups>().update(app, &s.project, &s.id, |s| {
                        if let Some(x) = s.rounds.get_mut(round).and_then(|r| r.shots.get_mut(index)) {
                            x.state = if result.is_ok() { "done".into() } else { "failed".into() };
                        }
                        if let Err(why) = result {
                            if !why.is_empty() {
                                s.problem = Some(why);
                            }
                        }
                    });
                });
            }
        });
        round_ready(&app, &project, &set);
    });
}

/// Draw one picture, look at it, and fix what came out wrong.
fn draw_shot(app: &AppHandle, s: &MockupSet, round: usize, index: usize, page: Option<&str>) -> Result<(), String> {
    let dir = set_dir(app, &s.project, &s.id)?;
    let out = dir.join(format!("r{}-{}.png", round + 1, index + 1));
    let size = drawing::size(&s.shape);
    let model = crate::settings::get(app).helper_model;
    let stop = || read_set(&dir).is_some_and(|s| s.state != "painting");
    let look_at: Vec<PathBuf> = s.references.iter().map(PathBuf::from).collect();
    let drawn = drawing::draw(app, &model, &drawing_request(s, &s.rounds[round].shots[index], page), &look_at, &stop)?;
    drawing::photograph(&drawn, &out, size)?;
    std::fs::write(out.with_extension("html"), &drawn).map_err(|e| e.to_string())?;
    app.state::<Mockups>().update(app, &s.project, &s.id, |s| {
        if let Some(x) = s.rounds.get_mut(round).and_then(|r| r.shots.get_mut(index)) {
            x.state = "checking".into();
            x.path = out.to_string_lossy().into_owned();
            x.tries = 1;
        }
    });
    // If the second look or its photo fails, the first drawing stands.
    if let Some(fixed) = drawing::look_again(app, &model, &drawn, &out, &stop) {
        if drawing::photograph(&fixed, &out, size).is_ok() {
            let _ = std::fs::write(out.with_extension("html"), &fixed);
        }
    }
    Ok(())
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
                round_ready(&app, &project, &set);
                return;
            };
            let shot = s.rounds[round].shots[index].clone();
            mockups.update(&app, &project, &set, |s| {
                if let Some(x) = s.rounds.last_mut().and_then(|r| r.shots.get_mut(index)) {
                    x.state = "painting".into();
                }
            });
            let (width, height) = size(&s.shape);
            let out = dir.join(format!("r{}-{}.png", round + 1, index + 1));
            // Later rounds start from the favorite, and stay closer to it each time.
            let from = (round > 0)
                .then(|| s.favorite_shot().map(|f| (PathBuf::from(&f.path), if round == 1 { 0.75 } else { 0.65 })))
                .flatten()
                .filter(|(p, _)| p.exists());
            let job = Paint { prompt: styled(&s.made_in, &shot.prompt), width, height, seed: images::random_seed(), out: out.clone(), preview: None, from };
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

/// Write the next round's descriptions from the user's favorite, then make them.
fn next_round(app: &AppHandle, project: &str, set: &str) {
    let mockups = app.state::<Mockups>();
    let Some(s) = set_dir(app, project, set).ok().and_then(|d| read_set(&d)) else { return };
    let Some(favorite) = s.favorite_shot().cloned() else { return };
    let takes = write_takes(app, &s, &favorite);
    let shots = takes.into_iter().map(|(label, prompt)| Shot { label, prompt, state: "waiting".into(), path: String::new(), tries: 0 }).collect();
    let mut started = false;
    let s = mockups.update(app, project, set, |s| {
        // The user may have settled, skipped or said no while this was being written.
        if s.state == "thinking" {
            s.rounds.push(Round { shots, pick: None });
            s.state = "painting".into();
            s.problem = None;
            started = true;
        }
    });
    if let Some(s) = s.filter(|_| started) {
        make_round(app, &s);
    }
}

/// Two fine-tuned versions of the favorite: Claude looks at it and writes them; if it can't, Arcmin
/// uses two changes that suit anything.
fn write_takes(app: &AppHandle, s: &MockupSet, favorite: &Shot) -> Vec<(String, String)> {
    let round = s.rounds.len();
    let count = ROUNDS[round.min(ROUNDS.len() - 1)];
    let passed: Vec<String> = s
        .rounds
        .iter()
        .flat_map(|r| &r.shots)
        .filter(|x| x.state == "done" && x.path != favorite.path)
        .map(|x| format!("- {}: {}", x.label, x.prompt))
        .collect();
    let how = if round == 1 {
        "Write two fine-tuned versions of it. Both keep its idea, style and main colors. One changes how things are arranged, \
         shaped or sized; the other changes the color balance, weight or finish. Each change should be easy to see side by side."
    } else {
        "This is the last round. Write two closely related versions that each try one clear improvement the user hasn't seen \
         yet. Learn from what they passed over: move away from it, toward what their favorite does well."
    };
    let what = if s.drawn() {
        "Each description says only what to change in the favorite, concretely (what moves, its new size, color or shape), in \
         under 60 words."
    } else {
        "Each description is the whole picture again with the change worked in: shapes, colors, materials, layout, light and \
         camera, in under 80 words. Never put people, avatars, players or characters in it, and no writing of any kind (no \
         signs with words, labels, logos or numbers). Leave out art style words; they're added later."
    };
    let ask = format!(
        "The picture is the user's favorite design mockup so far, for \"{subject}\".\nAbout it: {brief}\nIt was made from: \
         \"{prompt}\"\n\nThe user passed over these:\n{passed}\n\nWhat similar projects look like:\n{research}\n\n{how} Suggest \
         only what a good designer who knows these products would: simple, believable, buildable. No glow, glass, shine or \
         extra decoration.\n\n{what}\n\nReply with only {count} lines, each formatted as Label | description, where Label is 2 \
         to 4 words. No numbering, no other text.",
        subject = s.subject,
        brief = if s.brief.is_empty() { "(no more detail)" } else { &s.brief },
        prompt = favorite.prompt,
        passed = if passed.is_empty() { "(nothing)".to_string() } else { passed.join("\n") },
        research = s.research,
    );
    let mut content: Vec<Value> = drawing::picture_block(Path::new(&favorite.path)).into_iter().collect();
    content.push(json!({ "type": "text", "text": ask }));
    let dir = set_dir(app, &s.project, &s.id).ok();
    let stop = || dir.as_deref().and_then(read_set).is_some_and(|s| s.state != "thinking");
    let reply = drawing::ask(app, "sonnet", "You are a senior designer fine-tuning a design with its owner.", content, &stop).unwrap_or_default();
    let mut takes = read_takes(&reply, s.drawn());
    takes.truncate(count);
    let spare: [(&str, &str); 2] = [
        ("Bigger and simpler", "fewer, larger shapes with more space between them"),
        ("Warmer colors", "the same colors a little warmer and lighter, with softer contrast"),
    ];
    for (label, change) in spare.iter().skip(takes.len()).take(count - takes.len()) {
        takes.push((label.to_string(), if s.drawn() { change.to_string() } else { format!("{}, {change}", favorite.prompt) }));
    }
    takes
}

/// Read "Label | description" lines. Painted descriptions that mention people are left out.
fn read_takes(reply: &str, drawn: bool) -> Vec<(String, String)> {
    reply
        .lines()
        .filter_map(|l| {
            let (label, prompt) = l.split_once('|')?;
            let label = label.trim().trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | ' ' | '*')).trim_end_matches('*').trim();
            let prompt = prompt.trim();
            (!label.is_empty() && prompt.len() > 20 && (drawn || mentions_people(prompt).is_none()))
                .then(|| (label.chars().take(40).collect(), prompt.chars().take(1200).collect()))
        })
        .collect()
}

/// Most times one picture is painted before it's kept as it is.
const TRIES: u32 = 3;

/// Does the picture keep to the rules: no writing and no people? Claude Haiku looks (about two
/// seconds and a thousand tokens a picture). If it can't be asked, the picture counts as clean.
fn picture_is_clean(app: &AppHandle, path: &Path) -> bool {
    const ASK: &str = "Look closely at this picture of a 3D game scene, including signs, panels, screens, posters and \
         small details. Answer with exactly one word: TEXT if any letters, words, numbers or letter-like marks appear \
         anywhere; PEOPLE if any person, face, body or human figure appears anywhere (including on posters or screens); \
         otherwise CLEAN.";
    let Some(picture) = drawing::picture_block(path) else { return true };
    let began = std::time::Instant::now();
    let stop = || began.elapsed().as_secs() > 45;
    match drawing::ask(app, "haiku", "You check pictures. Answer with one word.", vec![picture, json!({ "type": "text", "text": ASK })], &stop) {
        Ok(v) => {
            let v = v.to_uppercase();
            !(v.starts_with("TEXT") || v.starts_with("PEOPLE"))
        }
        Err(_) => true,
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

/// The final pick: copy the favorite into the project folder and hand it to the helper.
fn finish(app: &AppHandle, s: &MockupSet) -> Result<(), String> {
    let project = app.state::<crate::projects::Projects>().get(app, &s.project)?;
    let folder = PathBuf::from(project.folder.ok_or("This project has no folder.")?);
    let rel = format!("mockups/{}", slug(&s.subject));
    let dir = folder.join("mockups").join(slug(&s.subject));
    let shot = s.favorite_shot().ok_or("Pick a favorite first.")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let final_path = dir.join("final.png");
    std::fs::copy(&shot.path, &final_path).map_err(|e| format!("Couldn't save the mockup in the project ({e})."))?;
    let has_page = s.drawn() && std::fs::copy(page_of(shot), dir.join("final.html")).is_ok();
    app.state::<Mockups>().update(app, &s.project, &s.id, |set| set.final_path = Some(final_path.to_string_lossy().into_owned()));
    let page = if has_page {
        format!(
            " The page it was drawn from is beside it, {}: read it for the exact colors, sizes, spacing, outlines and fonts. \
             It's a drawing, so build the real thing properly for the platform, and use real art where the drawing has stand-ins.",
            dir.join("final.html").display()
        )
    } else {
        String::new()
    };
    let text = format!(
        "Design Mockups are done for \"{subject}\". The user's final pick, \"{label}\", is saved at {path} (in the project as \
         {rel}/final.png). It was made from this description: \"{prompt}\"{page}\n\nOpen the picture with Read to see it, and use it as \
         your visual reference for {subject}: match its shapes, layout, colors, materials and mood as closely as the platform \
         allows. Go ahead and build it now.",
        subject = s.subject,
        label = shot.label,
        path = final_path.display(),
        prompt = shot.prompt,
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

    fn set(kind: &str) -> MockupSet {
        let shot = |label: &str| Shot { label: label.into(), prompt: "p".into(), state: "done".into(), path: format!("{label}.png"), tries: 1 };
        serde_json::from_value(json!({
            "id": "m1", "project": "j1", "helper": "h1", "helper_name": "Maya", "subject": "Shop", "brief": "", "kind": kind,
            "shape": "wide", "created": 0, "state": "picking", "rounds": [{ "shots": [shot("a"), shot("b")], "pick": null }],
        }))
        .unwrap()
    }

    fn next(s: &mut MockupSet, a: &str, b: &str) {
        let mut round = set("screen").rounds.remove(0);
        round.shots[0].label = a.into();
        round.shots[1].label = b.into();
        s.rounds.push(round);
        s.state = "picking".into();
    }

    #[test]
    fn the_favorite_carries_through_three_rounds() {
        let mut s = set("screen");
        // Round one has nothing to keep yet.
        assert!(!s.answer(None));
        assert!(s.answer(Some(1)));
        assert_eq!((s.state.as_str(), s.favorite_shot().unwrap().label.as_str()), ("thinking", "b"));
        next(&mut s, "c", "d");
        // Keeping the favorite moves on without changing it.
        assert!(s.answer(None));
        assert_eq!((s.state.as_str(), s.favorite_shot().unwrap().label.as_str()), ("thinking", "b"));
        next(&mut s, "e", "f");
        assert!(s.answer(Some(0)));
        assert_eq!((s.state.as_str(), s.favorite_shot().unwrap().label.as_str()), ("done", "e"));
        assert!(!s.open() && !s.answer(Some(1)));
    }

    #[test]
    fn failed_pictures_cannot_be_picked() {
        let mut s = set("scene");
        s.rounds[0].shots[0].state = "failed".into();
        assert!(!s.answer(Some(0)) && !s.answer(Some(7)));
        assert!(s.answer(Some(1)));
    }

    #[test]
    fn saying_no_asks_why_first() {
        let mut s = set("screen");
        s.answer(Some(0));
        let text = rejected_text(&s);
        assert!(text.contains("<choices multi>") && text.contains("Don't start new mockups yet"));
        assert!(text.contains("The closest so far was \"a\""));
    }

    #[test]
    fn calls_need_research_and_two_options() {
        let option = json!({ "label": "One", "prompt": "a tidy shop window" });
        let mut call = json!({ "subject": "Shop", "made_in": "website", "options": [option, option] });
        assert!(check(&call).unwrap_err().contains("Look first"));
        call["research"] = "x".repeat(200).into();
        call["options"] = json!([option]);
        assert!(check(&call).unwrap_err().contains("exactly 2"));
        call["options"] = json!([option, option]);
        call["references"] = json!(["not-a-full-path.png"]);
        if drawing::browser().is_some() {
            assert!(check(&call).unwrap_err().contains("full paths"));
        }
        assert_eq!(kind(&call), "screen");
    }

    #[test]
    fn takes_are_read_from_lines() {
        let reply = "1. Bigger buttons | Make the four buttons a third larger and move them down.\nnonsense\n**Warm** | Short";
        let takes = read_takes(reply, true);
        assert_eq!(takes.len(), 1);
        assert_eq!(takes[0].0, "Bigger buttons");
    }
}
