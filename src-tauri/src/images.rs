//! Image Studio: pictures from words, made on the user's own graphics card. Free, private, no
//! account.
//!
//! The engine is stable-diffusion.cpp (MIT), using Vulkan so it runs on NVIDIA, AMD and Intel
//! graphics. The model is FLUX.1 schnell (Apache 2.0), which needs only 4 steps a picture. Both
//! are downloaded once, on first use, into Arcmin's local data folder (shared by every profile).
//! Pictures are kept per profile, in its images folder, with images.json listing them.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

pub use crate::painter::Stopper;
use crate::painter::Fail;
use crate::profiles::{self, Profiles};

struct Part {
    label: &'static str,
    file: &'static str,
    url: &'static str,
    size: u64,
    sha256: &'static str,
}

/// The engine download is the Windows one, so other computers don't get Image Studio yet.
pub const SUPPORTED: bool = cfg!(windows);

const ENGINE_ZIP: &str = "engine.zip";
const MODELS: &str = "https://huggingface.co/second-state/FLUX.1-schnell-GGUF/resolve/main/";

/// Everything Image Studio needs, smallest first so the progress starts moving right away.
const PARTS: [Part; 5] = [
    Part {
        label: "Picture engine",
        file: ENGINE_ZIP,
        url: "https://github.com/leejet/stable-diffusion.cpp/releases/download/master-1247-bb5af6a/sd-master-bb5af6a-bin-win-vulkan-x64.zip",
        size: 32_690_540,
        sha256: "e7eb629d08ba95cb8352e4262e6c11f9151db61631c83619287dc916ca7cb59e",
    },
    Part {
        label: "Word reader (small)",
        file: "clip_l.safetensors",
        url: "clip_l.safetensors",
        size: 246_144_152,
        sha256: "660c6f5b1abae9dc498ac2d21e1347d2abdb0cf6c0c0c8576cd796491d9a6cdd",
    },
    Part {
        label: "Color decoder",
        file: "ae.safetensors",
        url: "ae.safetensors",
        size: 335_304_388,
        sha256: "afc8e28272cd15db3919bacdb6918ce9c1ed22e96cb12c4d5ed0fba823529e38",
    },
    Part {
        label: "Word reader (large)",
        file: "t5xxl-Q4_0.gguf",
        url: "t5xxl-Q4_0.gguf",
        size: 2_752_841_312,
        sha256: "098daa07ac5a926ebf2814a8e02ef1221eee53b8268db0d965ecb608603682de",
    },
    Part {
        label: "Painter",
        file: "flux1-schnell-Q4_0.gguf",
        url: "flux1-schnell-Q4_0.gguf",
        size: 6_688_845_536,
        sha256: "b338a7ab5c81600a54be46c4cf950edb3761a52ae163e419beafd250976fb566",
    },
];

fn url(part: &Part) -> String {
    if part.url.starts_with("https://") {
        part.url.to_string()
    } else {
        format!("{MODELS}{}", part.url)
    }
}

fn total_size() -> u64 {
    PARTS.iter().map(|p| p.size).sum()
}

/// Something Image Studio is doing, sent to the window as the `images` event.
#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Out {
    /// Downloading: overall bytes so far, and which part.
    Download { label: String, have: u64, total: u64 },
    /// Checking the downloaded files are whole.
    Checking { label: String },
    Ready,
    DownloadStopped { text: Option<String> },
    /// Making a picture: "load" (reading the model and the words), "paint" or "finish".
    Phase { phase: String },
    /// A painting step finished; `preview` says a new preview picture is waiting.
    Step { step: u32, steps: u32, preview: bool },
    Done { picture: Picture },
    Failed { text: String },
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Picture {
    pub id: String,
    pub prompt: String,
    pub width: u32,
    pub height: u32,
    pub seed: i64,
    pub created: u64,
    /// How long it took, in seconds.
    pub seconds: f32,
    /// Full path of the picture file.
    #[serde(default)]
    pub path: String,
}

#[derive(Serialize)]
pub struct PartStatus {
    label: &'static str,
    size: u64,
    have: u64,
}

#[derive(Serialize)]
pub struct Status {
    ready: bool,
    downloading: bool,
    making: bool,
    total: u64,
    have: u64,
    parts: Vec<PartStatus>,
    /// Where the pictures are saved.
    folder: String,
    /// The preview picture being painted, while making one.
    preview: String,
}

#[derive(Default)]
pub struct Images {
    /// Set to stop the download.
    stop_download: Arc<AtomicBool>,
    downloading: Arc<AtomicBool>,
    making: Stopper,
    studio_busy: AtomicBool,
    /// Held while the engine paints, so pictures take turns on the graphics card.
    pub(crate) engine: Mutex<()>,
    /// The engine kept loaded between pictures, while it's running.
    pub(crate) server: Mutex<Option<crate::painter::Server>>,
    list: Mutex<()>,
}

fn studio_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("image-studio");
    std::fs::create_dir_all(dir.join("models")).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn engine_exe(dir: &Path) -> PathBuf {
    dir.join("engine").join(if cfg!(windows) { "sd-cli.exe" } else { "sd-cli" })
}

fn part_path(dir: &Path, part: &Part) -> PathBuf {
    dir.join("models").join(part.file)
}

/// A part is in place: the engine is unpacked, or the model file is whole.
fn have_part(dir: &Path, part: &Part) -> bool {
    if part.file == ENGINE_ZIP {
        engine_exe(dir).exists()
    } else {
        part_path(dir, part).metadata().map(|m| m.len() == part.size).unwrap_or(false)
    }
}

fn part_bytes(dir: &Path, part: &Part) -> u64 {
    if have_part(dir, part) {
        return part.size;
    }
    let partial = dir.join("models").join(format!("{}.part", part.file));
    partial.metadata().map(|m| m.len().min(part.size)).unwrap_or(0)
}

fn images_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let dir = profiles::profile_dir(app, &profile.id)?.join("images");
    std::fs::create_dir_all(dir.join("work")).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

fn read_list(dir: &Path) -> Vec<Picture> {
    let mut list: Vec<Picture> = std::fs::read_to_string(dir.join("images.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    for p in &mut list {
        p.path = dir.join(format!("{}.png", p.id)).to_string_lossy().into_owned();
    }
    list.retain(|p| Path::new(&p.path).exists());
    list
}

fn write_list(dir: &Path, list: &[Picture]) -> Result<(), String> {
    std::fs::write(dir.join("images.json"), serde_json::to_string_pretty(list).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

impl Images {
    pub fn status(&self, app: &AppHandle) -> Result<Status, String> {
        let dir = studio_dir(app)?;
        let parts: Vec<PartStatus> = PARTS.iter().map(|p| PartStatus { label: p.label, size: p.size, have: part_bytes(&dir, p) }).collect();
        let images = images_dir(app)?;
        Ok(Status {
            ready: PARTS.iter().all(|p| have_part(&dir, p)),
            downloading: self.downloading.load(Ordering::SeqCst),
            making: self.studio_busy.load(Ordering::SeqCst),
            total: total_size(),
            have: parts.iter().map(|p| p.have).sum(),
            parts,
            folder: images.to_string_lossy().into_owned(),
            preview: images.join("work").join("preview.png").to_string_lossy().into_owned(),
        })
    }

    /// Download whatever is missing, in the background. Progress arrives as `images` events.
    pub fn download(&self, app: &AppHandle) -> Result<(), String> {
        if !SUPPORTED {
            return Err("Image Studio doesn't work on this computer yet.".into());
        }
        if self.downloading.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.stop_download.store(false, Ordering::SeqCst);
        let dir = studio_dir(app)?;
        let (app, stop, downloading) = (app.clone(), self.stop_download.clone(), self.downloading.clone());
        std::thread::spawn(move || {
            let result = download_all(&app, &dir, &stop);
            downloading.store(false, Ordering::SeqCst);
            let _ = match result {
                Ok(()) => app.emit("images", Out::Ready),
                Err(text) => app.emit("images", Out::DownloadStopped { text: (!stop.load(Ordering::SeqCst)).then_some(text) }),
            };
        });
        Ok(())
    }

    pub fn pause_download(&self) {
        self.stop_download.store(true, Ordering::SeqCst);
    }

    /// Delete the downloaded engine and model, to free the space.
    pub fn remove_model(&self, app: &AppHandle) -> Result<(), String> {
        if self.downloading.load(Ordering::SeqCst) {
            return Err("Pause the download first.".into());
        }
        let dir = studio_dir(app)?;
        // The kept-loaded engine holds the files open.
        crate::painter::shut_down(app);
        let _ = std::fs::remove_dir_all(dir.join("engine"));
        std::fs::remove_dir_all(dir.join("models")).map_err(|e| e.to_string())
    }

    pub fn list(&self, app: &AppHandle) -> Result<Vec<Picture>, String> {
        let _g = self.list.lock().map_err(|_| "busy")?;
        let mut list = read_list(&images_dir(app)?);
        list.reverse();
        Ok(list)
    }

    pub fn delete(&self, app: &AppHandle, id: &str) -> Result<(), String> {
        let _g = self.list.lock().map_err(|_| "busy")?;
        let dir = images_dir(app)?;
        let mut list = read_list(&dir);
        list.retain(|p| p.id != id);
        let _ = std::fs::remove_file(dir.join(format!("{id}.png")));
        write_list(&dir, &list)
    }

    pub fn path_of(&self, app: &AppHandle, id: &str) -> Result<PathBuf, String> {
        let path = images_dir(app)?.join(format!("{id}.png"));
        if !id.chars().all(|c| c.is_ascii_alphanumeric()) || !path.exists() {
            return Err("That picture is gone.".into());
        }
        Ok(path)
    }

    pub fn stop_making(&self) {
        self.making.stop();
    }

    /// Start making a picture. Progress and the finished picture arrive as `images` events.
    pub fn make(&self, app: &AppHandle, prompt: &str, width: u32, height: u32, seed: Option<i64>) -> Result<(), String> {
        let prompt = prompt.trim().chars().take(1500).collect::<String>();
        if prompt.is_empty() {
            return Err("Describe the picture first.".into());
        }
        if !is_ready(app) {
            return Err("Image Studio isn't downloaded yet.".into());
        }
        if self.studio_busy.swap(true, Ordering::SeqCst) {
            return Err("A picture is already being made.".into());
        }
        let (width, height) = (width.clamp(256, 1536) / 64 * 64, height.clamp(256, 1536) / 64 * 64);
        let seed = seed.unwrap_or_else(random_seed);
        let images = match images_dir(app) {
            Ok(d) => d,
            Err(e) => {
                self.studio_busy.store(false, Ordering::SeqCst);
                return Err(e);
            }
        };
        let id = format!("i{:x}", nanos());
        let job = Paint {
            prompt: prompt.clone(),
            width,
            height,
            seed,
            out: images.join(format!("{id}.png")),
            preview: Some(images.join("work").join("preview.png")),
            from: None,
        };
        let app = app.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let emitter = app.clone();
            let state = app.state::<Images>();
            let result = paint(&app, &job, &state.making, Arc::new(move |out| {
                let _ = emitter.emit("images", out);
            }));
            state.studio_busy.store(false, Ordering::SeqCst);
            match result {
                Ok(()) => {
                    let picture = Picture {
                        id,
                        prompt,
                        width,
                        height,
                        seed,
                        created: now(),
                        seconds: started.elapsed().as_secs_f32(),
                        path: job.out.to_string_lossy().into_owned(),
                    };
                    let saved = state.list.lock().map_err(|_| "busy".to_string()).and_then(|_g| {
                        let mut list = read_list(&images);
                        list.push(picture.clone());
                        write_list(&images, &list)
                    });
                    let _ = match saved {
                        Ok(()) => app.emit("images", Out::Done { picture }),
                        Err(text) => app.emit("images", Out::Failed { text }),
                    };
                }
                Err(text) => {
                    let _ = app.emit("images", Out::Failed { text });
                }
            }
        });
        Ok(())
    }
}

pub fn random_seed() -> i64 {
    (nanos() % 2_000_000_000) as i64
}

/// Is the engine and model downloaded?
pub fn is_ready(app: &AppHandle) -> bool {
    studio_dir(app).map(|dir| PARTS.iter().all(|p| have_part(&dir, p))).unwrap_or(false)
}

/// One picture for the engine to paint.
pub struct Paint {
    pub prompt: String,
    pub width: u32,
    pub height: u32,
    pub seed: i64,
    pub out: PathBuf,
    /// Where to keep a preview picture that updates each step, if wanted.
    pub preview: Option<PathBuf>,
    /// A picture to start from instead of a blank one, and how far to move away from it (0 to 1).
    pub from: Option<(PathBuf, f32)>,
}

pub type Progress = Arc<dyn Fn(Out) + Send + Sync>;

/// Tells the window the engine is painting, so its animations step back, until dropped.
struct EngineBusy(AppHandle);

impl EngineBusy {
    fn new(app: &AppHandle) -> Self {
        let _ = app.emit("engine", serde_json::json!({ "busy": true }));
        EngineBusy(app.clone())
    }
}

impl Drop for EngineBusy {
    fn drop(&mut self) {
        let _ = self.0.emit("engine", serde_json::json!({ "busy": false }));
    }
}

/// Paint one picture, waiting first for any picture already being painted (the graphics card
/// paints one at a time). Blocks until it's done. `slot` stops it; a stopped picture returns an
/// empty error.
pub fn paint(app: &AppHandle, job: &Paint, slot: &Stopper, progress: Progress) -> Result<(), String> {
    let dir = studio_dir(app)?;
    if !PARTS.iter().all(|p| have_part(&dir, p)) {
        return Err("Image Studio isn't downloaded yet.".into());
    }
    slot.reset();
    let state = app.state::<Images>();
    let _turn = match state.engine.try_lock() {
        Ok(turn) => turn,
        Err(_) => {
            progress(Out::Phase { phase: "queue".into() });
            state.engine.lock().map_err(|_| "The picture engine is busy.".to_string())?
        }
    };
    if slot.stopped() {
        return Err(String::new());
    }
    let _busy = EngineBusy::new(app);
    progress(Out::Phase { phase: "load".into() });
    if let Some(preview) = &job.preview {
        let _ = std::fs::remove_file(preview);
    }
    match crate::painter::paint(app, &dir, job, slot, &progress) {
        Ok(()) => return Ok(()),
        Err(Fail::Stopped) => return Err(String::new()),
        Err(Fail::Engine(why)) => {
            // Start over with the one-at-a-time engine, which needs no server.
            crate::painter::note_failure(&dir, &why);
            crate::painter::shut_down(app);
            progress(Out::Phase { phase: "load".into() });
        }
    }
    if slot.stopped() {
        return Err(String::new());
    }
    let models = dir.join("models");
    let mut cmd = Command::new(engine_exe(&dir));
    cmd.arg("--diffusion-model").arg(models.join("flux1-schnell-Q4_0.gguf"));
    cmd.arg("--vae").arg(models.join("ae.safetensors"));
    cmd.arg("--clip_l").arg(models.join("clip_l.safetensors"));
    cmd.arg("--t5xxl").arg(models.join("t5xxl-Q4_0.gguf"));
    cmd.args(["--cfg-scale", "1.0", "--sampling-method", "euler", "--steps", "4", "--vae-tiling"]);
    cmd.args(["-W", &job.width.to_string(), "-H", &job.height.to_string(), "-s", &job.seed.to_string()]);
    if let Some((start, strength)) = &job.from {
        cmd.arg("-i").arg(start).args(["--strength", &strength.to_string()]);
    }
    if let Some(preview) = &job.preview {
        cmd.args(["--preview", "proj", "--preview-interval", "1", "--preview-path"]).arg(preview);
    }
    cmd.arg("-o").arg(&job.out);
    cmd.arg("-p").arg(&job.prompt);
    cmd.current_dir(dir.join("engine")).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    profiles::no_window(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| format!("Couldn't start the picture engine ({e})."))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    *slot.child.lock().map_err(|_| "busy")? = Some(child);

    let log = Arc::new(Mutex::new(Watch::default()));
    let mut readers = Vec::new();
    for stream in [stdout.map(|s| Box::new(s) as Box<dyn Read + Send>), stderr.map(|s| Box::new(s) as Box<dyn Read + Send>)].into_iter().flatten() {
        let (progress, log, preview) = (progress.clone(), log.clone(), job.preview.clone());
        readers.push(std::thread::spawn(move || watch(&progress, stream, &log, preview.as_deref())));
    }
    for r in readers {
        let _ = r.join();
    }
    let status = slot.child.lock().ok().and_then(|mut m| m.take()).and_then(|mut c| c.wait().ok());
    if job.out.exists() {
        Ok(())
    } else if status.is_none() {
        Err(String::new())
    } else {
        let tail = log.lock().map(|w| w.lines.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap_or_default();
        Err(explain_failure(&tail))
    }
}

/// What the engine has said so far while making a picture.
#[derive(Default)]
struct Watch {
    lines: VecDeque<String>,
    phase: &'static str,
    step: u32,
}

/// Read the engine's output, turning its log and progress bars into progress events.
fn watch(progress: &Progress, mut stream: Box<dyn Read + Send>, log: &Mutex<Watch>, preview: Option<&Path>) {
    let mut buf = [0u8; 4096];
    let mut line = Vec::new();
    loop {
        let n = match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for &b in &buf[..n] {
            if b == b'\r' || b == b'\n' {
                if !line.is_empty() {
                    let text = String::from_utf8_lossy(&line).into_owned();
                    line.clear();
                    if let Ok(mut w) = log.lock() {
                        read_line(progress, &mut w, &text, preview);
                    }
                }
            } else {
                line.push(b);
            }
        }
    }
}

fn read_line(progress: &Progress, w: &mut Watch, text: &str, preview: Option<&Path>) {
    let lower = text.to_lowercase();
    if lower.contains("sampling using") || lower.contains("generating image") || lower.contains("sampling start") {
        if w.phase != "paint" {
            w.phase = "paint";
            progress(Out::Phase { phase: "paint".into() });
        }
    } else if lower.contains("sample completed") || lower.contains("sampling completed") || lower.contains("vae_decode") {
        if w.phase == "paint" {
            w.phase = "finish";
            progress(Out::Phase { phase: "finish".into() });
        }
    }
    // Progress bars look like "  |=====>     | 2/4 - 1.20s/it".
    if w.phase == "paint" {
        if let Some((step, steps)) = parse_progress(text) {
            if steps <= 100 && step != w.step && step > 0 {
                w.step = step;
                progress(Out::Step { step, steps, preview: preview.is_some_and(|p| p.exists()) });
            }
        }
    }
    if !text.contains('|') {
        w.lines.push_back(text.chars().take(300).collect());
        if w.lines.len() > 12 {
            w.lines.pop_front();
        }
    }
}

fn parse_progress(text: &str) -> Option<(u32, u32)> {

    let after = &text[text.rfind('|')? + 1..];
    let word = after.split_whitespace().next()?;
    let (a, b) = word.split_once('/')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn explain_failure(tail: &str) -> String {
    let lower = tail.to_lowercase();
    if lower.contains("out of memory") || lower.contains("outofdevicememory") || lower.contains("failed to allocate") {
        "Your graphics card ran out of memory. Try a smaller shape, or close games and other big apps.".into()
    } else if lower.contains("vulkan") && lower.contains("no ") {
        "The picture engine couldn't find a graphics card it can use.".into()
    } else {
        let last = tail.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        if last.is_empty() {
            "The picture engine stopped before finishing.".into()
        } else {
            format!("The picture engine stopped before finishing: {last}")
        }
    }
}

fn download_all(app: &AppHandle, dir: &Path, stop: &AtomicBool) -> Result<(), String> {
    for part in &PARTS {
        if have_part(dir, part) {
            continue;
        }
        // Everything saved so far in the other parts, including ones only partly downloaded.
        let rest: u64 = PARTS.iter().filter(|p| p.file != part.file).map(|p| part_bytes(dir, p)).sum();
        let dest = part_path(dir, part);
        if !dest.exists() {
            let mut last = Instant::now() - std::time::Duration::from_secs(1);
            fetch(part, &dest, stop, &mut |got| {
                if last.elapsed().as_millis() >= 250 {
                    last = Instant::now();
                    let _ = app.emit("images", Out::Download { label: part.label.into(), have: rest + got, total: total_size() });
                }
            })?;
        }
        let _ = app.emit("images", Out::Checking { label: part.label.into() });
        if !sha256_matches(&dest, part.sha256, stop)? {
            let _ = std::fs::remove_file(&dest);
            return Err(format!("The {} didn't download correctly. Press Download to try again.", part.label.to_lowercase()));
        }
        if part.file == ENGINE_ZIP {
            unpack(&dest, &dir.join("engine"))?;
            let _ = std::fs::remove_file(&dest);
        }
        let _ = app.emit("images", Out::Download { label: part.label.into(), have: rest + part.size, total: total_size() });
    }
    Ok(())
}

/// Download one file, picking up where an earlier try stopped.
fn fetch(part: &Part, dest: &Path, stop: &AtomicBool, progress: &mut dyn FnMut(u64)) -> Result<(), String> {
    let partial = dest.with_file_name(format!("{}.part", part.file));
    let mut have = partial.metadata().map(|m| m.len()).unwrap_or(0);
    if have > part.size {
        let _ = std::fs::remove_file(&partial);
        have = 0;
    }
    if have < part.size {
        let mut request = ureq::get(&url(part)).header("User-Agent", "Arcmin");
        if have > 0 {
            request = request.header("Range", &format!("bytes={have}-"));
        }
        let mut response = request.call().map_err(|e| format!("Couldn't reach the download ({e}). Check your internet and press Download again."))?;
        let resumed = response.status() == 206;
        let mut file = if resumed {
            OpenOptions::new().append(true).open(&partial)
        } else {
            have = 0;
            File::create(&partial)
        }
        .map_err(|e| format!("Couldn't save the download ({e})."))?;
        let mut reader = response.body_mut().as_reader();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if stop.load(Ordering::SeqCst) {
                return Err("Paused".into());
            }
            let n = reader.read(&mut buf).map_err(|e| format!("The download was interrupted ({e}). Press Download to pick up where it stopped."))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|e| format!("Couldn't save the download ({e}). Is the disk full?"))?;
            have += n as u64;
            progress(have);
        }
        file.flush().map_err(|e| e.to_string())?;
    }
    if have != part.size {
        return Err("The download ended early. Press Download to pick up where it stopped.".into());
    }
    std::fs::rename(&partial, dest).map_err(|e| e.to_string())
}

fn sha256_matches(path: &Path, expected: &str, stop: &AtomicBool) -> Result<bool, String> {
    let mut file = BufReader::with_capacity(1 << 20, File::open(path).map_err(|e| e.to_string())?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if stop.load(Ordering::SeqCst) {
            return Err("Paused".into());
        }
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(hex == expected)
}

fn unpack(zip_path: &Path, to: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let file = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Couldn't open the picture engine ({e})."))?;
    archive.extract(to).map_err(|e| format!("Couldn't unpack the picture engine ({e})."))
}

/// Turn a short idea into a richer picture description, using Claude (the user's own plan).
pub fn polish(app: &AppHandle, idea: &str) -> Result<String, String> {
    let idea = idea.trim();
    if idea.is_empty() {
        return Err("Type an idea first.".into());
    }
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let dir = images_dir(app)?.join("work");
    let mut cmd = Command::new(crate::kepler::claude_program());
    if let Some(claude) = profiles::claude_dir(app, &profile) {
        cmd.env("CLAUDE_CONFIG_DIR", claude);
    }
    let ask = format!(
        "Rewrite this idea as a description for an image generator (FLUX). Keep the person's idea and \
         subject exactly; add helpful detail about setting, lighting, colors, mood, style and camera. \
         One paragraph, under 70 words, no lists, no quotes, no preamble. Reply with only the \
         description.\n\nIdea: {idea}"
    );
    // The request goes first: the tool list after it takes every word that follows.
    cmd.arg("-p").arg(ask);
    cmd.args(["--model", "haiku", "--output-format", "text", "--strict-mcp-config", "--disallowedTools", "Bash", "PowerShell", "Write", "Edit", "Read", "Glob", "Grep", "WebSearch", "WebFetch"]);
    cmd.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    profiles::no_window(&mut cmd);
    let out = cmd.output().map_err(crate::kepler::start_problem)?;
    let text = String::from_utf8_lossy(&out.stdout).trim().trim_matches('"').trim().to_string();
    if !out.status.success() || text.is_empty() {
        return Err("Claude couldn't polish that just now. Try again in a moment.".into());
    }
    Ok(text)
}
