//! The picture engine kept loaded between pictures. Starting the engine and loading the model
//! took most of each picture's time, so the engine runs as a small local server while pictures are
//! being made: the first picture waits for the model, the rest start right away. It listens only on
//! this computer, answers only to a key made fresh each time it starts, keeps 1 GB of graphics
//! memory free for other programs, and shuts down after a few idle minutes to give the memory
//! back. If anything about it fails, pictures fall back to the one-at-a-time engine.

use std::fs::File;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

use crate::images::{Images, Out, Paint, Progress};
use crate::profiles;

/// How long the engine stays loaded with nothing to paint.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// The same, when the user asked Arcmin to save memory: long enough to get through a batch of pictures.
const IDLE_SAVING: Duration = Duration::from_secs(30);
/// How long the engine may take to start and load the model.
const START: Duration = Duration::from_secs(120);

pub struct Server {
    child: Child,
    port: u16,
    key: String,
    last_used: Instant,
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

/// Stops a picture being painted, by either engine.
#[derive(Default)]
pub struct Stopper {
    pub(crate) child: Mutex<Option<Child>>,
    stopped: AtomicBool,
}

impl Stopper {
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut child) = self.child.lock() {
            if let Some(mut c) = child.take() {
                let _ = c.kill();
            }
        }
    }

    pub(crate) fn reset(&self) {
        self.stopped.store(false, Ordering::SeqCst);
    }

    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

/// Why the kept-loaded engine didn't make the picture.
pub enum Fail {
    /// The user stopped it.
    Stopped,
    /// The engine had a problem; the one-at-a-time engine should try instead.
    Engine(String),
}

/// Paint one picture with the kept-loaded engine, starting it first if needed. The caller holds
/// the engine's turn.
pub fn paint(app: &AppHandle, dir: &Path, job: &Paint, slot: &Stopper, progress: &Progress) -> Result<(), Fail> {
    let state = app.state::<Images>();
    let (base, key) = {
        let mut server = state.server.lock().map_err(|_| Fail::Engine("busy".into()))?;
        let alive = server.as_mut().is_some_and(|s| matches!(s.child.try_wait(), Ok(None)));
        if !alive {
            if let Some(mut old) = server.take() {
                let _ = old.child.kill();
            }
            *server = Some(start(app, dir, slot)?);
        }
        let s = server.as_ref().ok_or_else(|| Fail::Engine("no engine".into()))?;
        (s.url(""), s.key.clone())
    };
    if slot.stopped() {
        return Err(Fail::Stopped);
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut body = json!({
        "prompt": job.prompt,
        "width": job.width,
        "height": job.height,
        "seed": job.seed,
        "steps": 4,
        "cfg_scale": 1.0,
        "sampler_name": "euler",
    });
    let mut path = "txt2img";
    if let Some((start, strength)) = &job.from {
        let picture = std::fs::read(start).map_err(|e| Fail::Engine(e.to_string()))?;
        body["init_images"] = json!([base64::engine::general_purpose::STANDARD.encode(picture)]);
        body["denoising_strength"] = json!(strength);
        path = "img2img";
    }
    let body = body.to_string();

    // The picture is asked for on its own thread; this one watches its progress.
    let (tx, rx) = mpsc::channel();
    {
        let (agent, url, key) = (agent.clone(), format!("{base}/sdapi/v1/{path}"), key.clone());
        std::thread::spawn(move || {
            let result = agent
                .post(&url)
                .header("Authorization", &format!("Bearer {key}"))
                .header("Content-Type", "application/json")
                .send(&body)
                .map_err(|e| e.to_string())
                .and_then(|mut r| {
                    let status = r.status().as_u16();
                    let bytes = r.body_mut().with_config().limit(128 << 20).read_to_vec().map_err(|e| e.to_string())?;
                    Ok((status, bytes))
                });
            let _ = tx.send(result);
        });
    }

    let mut step = 0;
    let answer = loop {
        match rx.recv_timeout(Duration::from_millis(400)) {
            Ok(answer) => break answer,
            Err(mpsc::RecvTimeoutError::Disconnected) => break Err("The engine stopped answering.".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if slot.stopped() {
            // The engine's own interrupt can make the graphics driver reset mid-step, so the
            // engine is closed instead, as the one-at-a-time engine always was. The next picture
            // loads it again.
            shut_down(app);
            return Err(Fail::Stopped);
        }
        let Some(p) = get_json(&agent, &format!("{base}/sdapi/v1/progress?skip_current_image=false"), &key) else {
            continue;
        };
        let (now, steps) = (p["state"]["sampling_step"].as_u64().unwrap_or(0) as u32, p["state"]["sampling_steps"].as_u64().unwrap_or(0) as u32);
        if steps == 0 || now == 0 || now == step || steps > 100 {
            continue;
        }
        if step == 0 {
            progress(Out::Phase { phase: "paint".into() });
        }
        step = now;
        let mut has_preview = false;
        if let (Some(path), Some(picture)) = (&job.preview, p["current_image"].as_str()) {
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(picture) {
                let part = path.with_extension("part");
                has_preview = std::fs::write(&part, bytes).is_ok() && std::fs::rename(&part, path).is_ok();
            }
        }
        progress(Out::Step { step, steps, preview: has_preview });
        if step == steps {
            progress(Out::Phase { phase: "finish".into() });
        }
    };
    if slot.stopped() {
        return Err(Fail::Stopped);
    }

    let (status, bytes) = answer.map_err(Fail::Engine)?;
    let answer: Value = serde_json::from_slice(&bytes).map_err(|_| Fail::Engine(format!("The engine answered {status}.")))?;
    let Some(picture) = answer["images"][0].as_str() else {
        let why = answer["error"].as_str().unwrap_or("no picture").to_string();
        return Err(Fail::Engine(why));
    };
    let png = base64::engine::general_purpose::STANDARD.decode(picture).map_err(|e| Fail::Engine(e.to_string()))?;
    std::fs::write(&job.out, png).map_err(|e| Fail::Engine(e.to_string()))?;
    if let Ok(mut server) = state.server.lock() {
        if let Some(s) = server.as_mut() {
            s.last_used = Instant::now();
        }
    }
    Ok(())
}

fn get_json(agent: &ureq::Agent, url: &str, key: &str) -> Option<Value> {
    let mut r = agent.get(url).header("Authorization", &format!("Bearer {key}")).call().ok()?;
    if r.status().as_u16() != 200 {
        return None;
    }
    let bytes = r.body_mut().with_config().limit(16 << 20).read_to_vec().ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Start the engine and wait until it answers.
fn start(app: &AppHandle, dir: &Path, slot: &Stopper) -> Result<Server, Fail> {
    let exe = dir.join("engine").join(if cfg!(windows) { "sd-server.exe" } else { "sd-server" });
    if !exe.exists() {
        return Err(Fail::Engine("This engine has no server.".into()));
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| Fail::Engine(e.to_string()))?;
    let key = fresh_key(port);
    let key_file = dir.join("server.key");
    std::fs::write(&key_file, &key).map_err(|e| Fail::Engine(e.to_string()))?;
    // Keep the last run's log too: it's the one that explains a failure.
    let _ = std::fs::rename(dir.join("server.log"), dir.join("server-previous.log"));
    let log = File::create(dir.join("server.log")).map_err(|e| Fail::Engine(e.to_string()))?;
    let log2 = log.try_clone().map_err(|e| Fail::Engine(e.to_string()))?;

    let models = dir.join("models");
    let mut cmd = Command::new(exe);
    cmd.arg("--diffusion-model").arg(models.join("flux1-schnell-Q4_0.gguf"));
    cmd.arg("--vae").arg(models.join("ae.safetensors"));
    cmd.arg("--clip_l").arg(models.join("clip_l.safetensors"));
    cmd.arg("--t5xxl").arg(models.join("t5xxl-Q4_0.gguf"));
    cmd.args(["--cfg-scale", "1.0", "--sampling-method", "euler", "--steps", "4", "--vae-tiling"]);
    // Leave 1 GB of graphics memory free, so other programs (and the screen) keep running.
    cmd.args(["--max-vram", "-1"]);
    cmd.args(["--listen-ip", "127.0.0.1", "--listen-port", &port.to_string()]);
    cmd.arg("--api-key-file").arg(&key_file);
    cmd.arg("--output-dir").arg(dir.join("server-output"));
    cmd.current_dir(dir.join("engine")).stdin(Stdio::null()).stdout(log).stderr(log2);
    profiles::no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| Fail::Engine(e.to_string()))?;
    end_with_arcmin(&child);

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .http_status_as_error(false)
        .build()
        .into();
    let began = Instant::now();
    let server = loop {
        if slot.stopped() {
            let _ = child.kill();
            let _ = std::fs::remove_file(&key_file);
            return Err(Fail::Stopped);
        }
        if let Ok(Some(_)) = child.try_wait() {
            let _ = std::fs::remove_file(&key_file);
            let tail = std::fs::read_to_string(dir.join("server.log")).unwrap_or_default();
            let tail: String = tail.lines().rev().take(3).collect::<Vec<_>>().join(" / ");
            return Err(Fail::Engine(format!("The engine closed while starting: {tail}")));
        }
        if began.elapsed() > START {
            let _ = child.kill();
            let _ = std::fs::remove_file(&key_file);
            return Err(Fail::Engine("The engine took too long to start.".into()));
        }
        let probe = Server { child, port, key: key.clone(), last_used: Instant::now() };
        if get_json(&agent, &probe.url("/sdapi/v1/progress?skip_current_image=true"), &key).is_some() {
            break probe;
        }
        child = probe.child;
        std::thread::sleep(Duration::from_millis(300));
    };
    // The engine read its key when it started: nothing else needs it on disk.
    let _ = std::fs::remove_file(&key_file);
    watch_idle(app.clone());
    Ok(server)
}

/// A key nobody else can guess, for this run of the engine only. Each RandomState is seeded by
/// the operating system's random source.
fn fresh_key(port: u16) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = Sha256::new();
    for _ in 0..4 {
        let mut r = std::collections::hash_map::RandomState::new().build_hasher();
        r.write_u16(port);
        h.update(r.finish().to_le_bytes());
    }
    h.update(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos().to_le_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Shut the engine down once it has sat idle long enough.
fn watch_idle(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(10));
        let idle = if crate::settings::get(&app).quick_unload { IDLE_SAVING } else { IDLE };
        let state = app.state::<Images>();
        // Never while a picture is being painted.
        let Ok(_turn) = state.engine.try_lock() else { continue };
        let Ok(mut server) = state.server.lock() else { return };
        let Some(s) = server.as_mut() else { return };
        let gone = !matches!(s.child.try_wait(), Ok(None));
        if gone || s.last_used.elapsed() > idle {
            let _ = s.child.kill();
            let _ = s.child.wait();
            *server = None;
            return;
        }
    });
}

/// Note why the kept-loaded engine failed, in a small log beside it.
pub fn note_failure(dir: &Path, why: &str) {
    use std::io::Write;
    let path = dir.join("problems.log");
    // Keep it small: start over past 64 KB.
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 64 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{when} {why}");
    }
}

/// Stop the engine now, if it's running (before its files are deleted, say).
pub fn shut_down(app: &AppHandle) {
    let state = app.state::<Images>();
    let old = state.server.lock().ok().and_then(|mut server| server.take());
    if let Some(mut s) = old {
        let _ = s.child.kill();
        let _ = s.child.wait();
    }
}

/// Make sure the engine closes when Arcmin does, even if Arcmin is stopped suddenly: it holds a
/// lot of memory, and nothing else would close it.
#[cfg(windows)]
fn end_with_arcmin(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    // One job for Arcmin's whole life; Windows closes it, and so the engine, when Arcmin ends.
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        job as usize
    });
    if job != 0 {
        unsafe {
            AssignProcessToJobObject(job as *mut core::ffi::c_void, child.as_raw_handle() as *mut core::ffi::c_void);
        }
    }
}

#[cfg(not(windows))]
fn end_with_arcmin(_child: &Child) {}
