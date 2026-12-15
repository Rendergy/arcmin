//! Drawn mockups: screens (game menus, websites, apps, software, icons, logos) are written by Claude
//! as one still page and photographed with the browser that's already on the computer. A picture
//! painter can't do real words, buttons and layouts; a page can, and it looks like what will be built.
//!
//! A page can't run anything or load anything: its scripts are off and nothing outside it is allowed.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::profiles::{self, Profiles};

const DRAWING: &str = include_str!("design/drawing.md");
const NOT_AI: &str = include_str!("design/not-ai.md");
const ROBLOX: &str = include_str!("design/roblox.md");
const GAME: &str = include_str!("design/game.md");
const WEBSITE: &str = include_str!("design/website.md");
const APP: &str = include_str!("design/app.md");
const SOFTWARE: &str = include_str!("design/software.md");

/// The fonts Arcmin brings for drawn mockups: the name a page uses, and the file.
const FONTS: [(&str, &[u8]); 7] = [
    ("Fredoka", include_bytes!("design/fonts/Fredoka.ttf")),
    ("Luckiest Guy", include_bytes!("design/fonts/LuckiestGuy.ttf")),
    ("Bangers", include_bytes!("design/fonts/Bangers.ttf")),
    ("Nunito", include_bytes!("design/fonts/Nunito.ttf")),
    ("Oswald", include_bytes!("design/fonts/Oswald.ttf")),
    ("Work Sans", include_bytes!("design/fonts/WorkSans.ttf")),
    ("Bitter", include_bytes!("design/fonts/Bitter.ttf")),
];

/// What good, current work of this kind really looks like, and what makes a design look AI-made.
pub fn knowledge(made_in: &str) -> String {
    let kind = match made_in {
        "roblox" => ROBLOX,
        "game" => GAME,
        "website" => WEBSITE,
        "app" => APP,
        "software" => SOFTWARE,
        _ => "",
    };
    format!("{kind}\n{NOT_AI}")
}

/// What a helper on a project should know about design, whatever they're asked to build.
pub fn project_knowledge(kind: &crate::projects::Kind, about: &str) -> String {
    use crate::projects::Kind;
    let roblox = about.to_lowercase().contains("roblox");
    let parts: &[&str] = match kind {
        Kind::Game if roblox => &[ROBLOX],
        Kind::Game => &[GAME],
        Kind::Website => &[WEBSITE],
        Kind::App => &[APP, SOFTWARE],
        Kind::Mix if roblox => &[ROBLOX, WEBSITE, APP],
        Kind::Mix => &[GAME, WEBSITE, APP],
    };
    format!("{}\n{NOT_AI}", parts.join("\n"))
}

/// Page sizes. A browser window can't be narrower than 500, so phone screens are drawn large.
pub fn size(shape: &str) -> (u32, u32) {
    match shape {
        "wide" => (1280, 720),
        "tall" => (540, 960),
        _ => (900, 900),
    }
}

/// The browser that photographs the pages: Edge comes with Windows; Chrome works too.
pub fn browser() -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Some(dir) = std::env::var_os(var).map(PathBuf::from) {
                places.push(dir.join("Microsoft/Edge/Application/msedge.exe"));
                places.push(dir.join("Google/Chrome/Application/chrome.exe"));
            }
        }
    } else {
        places.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into());
        places.push("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge".into());
    }
    places.into_iter().find(|p| p.exists())
}

/// A picture as Claude takes it.
pub fn picture_block(path: &Path) -> Option<Value> {
    let kind = match path.extension()?.to_str()?.to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => return None,
    };
    let (bytes, kind) = crate::pictures::shrink(std::fs::read(path).ok()?, kind).ok()?;
    Some(json!({ "type": "image", "source": { "type": "base64", "media_type": kind, "data": base64::engine::general_purpose::STANDARD.encode(bytes) } }))
}

/// Ask Claude one question, with pictures if any, and wait for the whole answer. It has no tools.
/// `stop` is checked while waiting; a stopped question returns an empty error.
pub fn ask(app: &AppHandle, model: &str, system: &str, content: Vec<Value>, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let work = profiles::profile_dir(app, &profile.id)?.join("images").join("work");
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(crate::kepler::claude_program());
    if let Some(claude) = profiles::claude_dir(app, &profile) {
        cmd.env("CLAUDE_CONFIG_DIR", claude);
    }
    cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--effort", "medium"]);
    if model != "default" {
        cmd.args(["--model", model]);
    }
    cmd.args(["--system-prompt", system, "--tools", "", "--strict-mcp-config", "--setting-sources", "", "--no-session-persistence"]);
    cmd.current_dir(work).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    profiles::no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(crate::kepler::start_problem)?;
    // Written and read on their own threads, so a stuck question can be given up on.
    if let Some(mut stdin) = child.stdin.take() {
        let message = json!({ "type": "user", "message": { "role": "user", "content": content } });
        std::thread::spawn(move || {
            let _ = writeln!(stdin, "{message}");
        });
    }
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            let _ = tx.send(text);
        });
    }
    let began = Instant::now();
    let answer = loop {
        match rx.recv_timeout(Duration::from_millis(400)) {
            Ok(text) => break Ok(text),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Err("Claude stopped before answering.".to_string()),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if stop() => break Err(String::new()),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if began.elapsed() > Duration::from_secs(420) => {
                break Err("Claude took too long to answer.".to_string());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let result = answer?
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|j| j["type"] == "result")
        .ok_or("Claude stopped before answering.")?;
    let text = result["result"].as_str().unwrap_or("").trim().to_string();
    if result["is_error"].as_bool().unwrap_or(false) || text.is_empty() {
        return Err(if text.is_empty() { "Claude couldn't answer.".into() } else { text });
    }
    Ok(text)
}

/// Draw a page from what's asked, with pictures to look at first.
pub fn draw(app: &AppHandle, model: &str, ask_for: &str, look_at: &[PathBuf], stop: &dyn Fn() -> bool) -> Result<String, String> {
    let mut content: Vec<Value> = look_at.iter().filter_map(|p| picture_block(p)).collect();
    content.push(json!({ "type": "text", "text": ask_for }));
    page_in(&ask(app, model, DRAWING, content, stop)?).ok_or("That drawing didn't come out right.".into())
}

/// Show Claude the photo of its page, and return the page with its faults fixed (None: no faults).
pub fn look_again(app: &AppHandle, model: &str, page: &str, photo: &Path, stop: &dyn Fn() -> bool) -> Option<String> {
    let text = format!(
        "This is the photo of the page you drew (the page is below). Look at it as a strict art director. Find real faults \
         only: anything cut off, overlapping, out of its box, misaligned, unreadable, badly drawn or hard to recognize, or \
         that looks AI-made. Keep the design itself the same.\nIf there are none, reply with only: OK\nOtherwise reply with \
         only the fixes, up to 12, each exactly in this form:\n<<<<\ntext copied exactly from the page, appearing only once \
         in it\n====\nwhat replaces it\n>>>>\n\n{page}"
    );
    let reply = ask(app, model, DRAWING, vec![picture_block(photo)?, json!({ "type": "text", "text": text })], stop).ok()?;
    let fixed = apply_fixes(page, &reply);
    (fixed != page).then_some(fixed)
}

/// Put `<<<< old ==== new >>>>` fixes into a page. A fix whose old text isn't there exactly once is left out.
fn apply_fixes(page: &str, reply: &str) -> String {
    let mut page = page.to_string();
    let reply = reply.replace("\r\n", "\n");
    for part in reply.split("<<<<\n").skip(1) {
        let Some((old, rest)) = part.split_once("\n====\n") else { continue };
        let Some(end) = rest.find(">>>>") else { continue };
        let new = rest[..end].strip_suffix('\n').unwrap_or(&rest[..end]);
        if !old.trim().is_empty() && page.matches(old).count() == 1 {
            page = page.replacen(old, new, 1);
        }
    }
    page
}

/// The page in a reply, without anything said around it.
fn page_in(reply: &str) -> Option<String> {
    let reply = reply.replace("\r\n", "\n");
    let lower = reply.to_ascii_lowercase();
    let start = lower.find("<!doctype").or_else(|| lower.find("<html"))?;
    let end = lower.rfind("</html>")? + "</html>".len();
    (start < end && lower[start..end].contains("<head")).then(|| reply[start..end].to_string())
}

/// The page ready to photograph: locked down, with the fonts it names put in.
fn locked(page: &str) -> Option<String> {
    let lower = page.to_ascii_lowercase();
    let head = lower.find("<head")?;
    let after = head + lower[head..].find('>')? + 1;
    let mut add = String::from(
        "<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src \
         'unsafe-inline'; font-src data:; img-src data:\"><style>",
    );
    for (name, bytes) in FONTS.iter().filter(|(name, _)| page.contains(name)) {
        add.push_str(&format!(
            "@font-face{{font-family:\"{name}\";font-weight:100 1000;src:url(data:font/ttf;base64,{})}}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ));
    }
    add.push_str("</style>");
    // Nothing may come before the lock-down, so whatever stood before the head is dropped.
    Some(format!("<!doctype html><html><head>{add}{}", &page[after..]))
}

/// Photograph a page to a PNG at one and a half times its size.
pub fn photograph(page: &str, out: &Path, (width, height): (u32, u32)) -> Result<(), String> {
    let browser = browser().ok_or("Arcmin needs Microsoft Edge or Google Chrome to show drawn mockups.")?;
    let page = locked(page).ok_or("That drawing didn't come out right.")?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    // Each photo gets its own browser folder: two at once can't share one, and the user's own
    // browser is never touched.
    let tag = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = std::env::temp_dir().join(format!("arcmin-mockup-{nanos:x}-{tag}"));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (file, shot) = (dir.join("page.html"), dir.join("shot.png"));
    std::fs::write(&file, page).map_err(|e| e.to_string())?;
    let url = tauri::Url::from_file_path(&file).map_err(|_| "That drawing couldn't be opened.")?;
    let mut cmd = Command::new(browser);
    cmd.args(["--headless=new", "--no-first-run", "--no-default-browser-check", "--disable-extensions", "--disable-sync", "--hide-scrollbars"]);
    cmd.arg("--force-device-scale-factor=1.5").arg(format!("--window-size={width},{height}"));
    cmd.arg(format!("--user-data-dir={}", dir.join("browser").display()));
    cmd.arg(format!("--screenshot={}", shot.display())).arg(url.as_str());
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    profiles::no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("Couldn't photograph the drawing ({e})."))?;
    // Edge can hand the work to another process and return first, so wait for the photo itself.
    let began = Instant::now();
    let mut done = Err("The drawing couldn't be photographed.".to_string());
    while began.elapsed() < Duration::from_secs(40) {
        std::thread::sleep(Duration::from_millis(150));
        if let Some(bytes) = std::fs::read(&shot).ok().filter(|b| !b.is_empty() && image::load_from_memory(b).is_ok()) {
            done = std::fs::write(out, bytes).map_err(|e| e.to_string());
            break;
        }
    }
    std::thread::spawn(move || {
        // It closes by itself after the photo; its folder stays locked until then.
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(500));
            if std::fs::remove_dir_all(&dir).is_ok() {
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    });
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<!doctype html><html><head><style>html,body{margin:0;background:#0a0}b{font-family:Fredoka}</style></head><body><b>Shop</b></body></html>";

    #[test]
    fn pages_are_found_in_replies() {
        assert_eq!(page_in(&format!("Here it is:\n```html\n{PAGE}\n```")).as_deref(), Some(PAGE));
        assert_eq!(page_in("Sorry, I can't draw that."), None);
    }

    #[test]
    fn fixes_go_in_only_when_they_match_once() {
        let reply = "<<<<\n#0a0\n====\n#00a\n>>>>\n<<<<\nnot there\n====\nx\n>>>>\n<<<<\nhtml\n====\nx\n>>>>";
        assert_eq!(apply_fixes(PAGE, reply), PAGE.replace("#0a0", "#00a"));
        assert_eq!(apply_fixes(PAGE, "OK"), PAGE);
    }

    #[test]
    fn pages_are_locked_down_first() {
        let page = locked(&PAGE.replace("<head>", "<script>1</script><head lang=\"en\">")).unwrap();
        assert!(page.starts_with("<!doctype html><html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\""));
        assert!(!page.contains("<script>"));
        assert!(page.contains("font-family:\"Fredoka\"") && !page.contains("font-family:\"Bitter\""));
    }

    /// Needs a browser, so it passes quietly on a computer without one.
    #[test]
    fn a_page_is_photographed() {
        if browser().is_none() {
            return;
        }
        let out = std::env::temp_dir().join(format!("arcmin-photo-test-{}.png", std::process::id()));
        photograph(PAGE, &out, size("tall")).unwrap();
        let photo = image::open(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        assert_eq!((photo.width(), photo.height()), (810, 1440));
        assert_eq!(photo.to_rgb8().get_pixel(800, 1430).0, [0, 170, 0]);
    }
}
