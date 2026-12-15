//! Separate copies: each helper hired into a project gets their own copy of it (a git worktree on
//! their own branch), so several helpers can work at once without changing the same files under each
//! other. The user's project folder stays the main copy. When a helper finishes a turn, Arcmin saves
//! their work and merges it into the main copy, so the user always sees the latest there; before a
//! helper's next turn, it brings teammates' work into their copy. Copies live in Arcmin's local data
//! folder (not the project folder, which may sync to the cloud). A project without git gets it set
//! up the first time. Without git installed, helpers share the project folder as before.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use tauri::{AppHandle, Manager};

use crate::profiles;

/// Files a new repository leaves out: big folders that tools rebuild.
const IGNORE: &str = "node_modules/\ntarget/\ndist/\nbuild/\n.venv/\n__pycache__/\n*.log\n.DS_Store\nThumbs.db\n";

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir).args(args);
    profiles::no_window(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { String::from_utf8_lossy(&out.stdout).trim().to_string() } else { err })
    }
}

/// Commit everything in `dir`. Arcmin signs its own saves when git has no name set up.
fn save_all(dir: &Path, message: &str) -> Result<bool, String> {
    if git(dir, &["status", "--porcelain"])?.is_empty() {
        return Ok(false);
    }
    git(dir, &["add", "-A"])?;
    let named = git(dir, &["config", "user.email"]).is_ok_and(|e| !e.is_empty());
    let mut args: Vec<&str> = if named { vec![] } else { vec!["-c", "user.name=Arcmin", "-c", "user.email=arcmin@localhost"] };
    args.extend(["commit", "--no-verify", "-q", "-m", message]);
    git(dir, &args)?;
    Ok(true)
}

/// Is git installed? Only a yes is remembered, because Arcmin can install git while it runs.
pub fn available() -> bool {
    static HAVE: OnceLock<()> = OnceLock::new();
    if HAVE.get().is_some() {
        return true;
    }
    // A Mac without git has a stand-in that opens an install window whenever it runs, so ask
    // whether the real one is there first.
    if cfg!(target_os = "macos") {
        let brewed = ["/opt/homebrew/bin/git", "/usr/local/bin/git"].iter().any(|p| Path::new(p).exists());
        if !brewed && !Command::new("/usr/bin/xcode-select").arg("-p").output().is_ok_and(|o| o.status.success()) {
            return false;
        }
    }
    let mut cmd = Command::new("git");
    cmd.arg("--version");
    profiles::no_window(&mut cmd);
    let found = cmd.output().is_ok_and(|o| o.status.success());
    if found {
        let _ = HAVE.set(());
    }
    found
}

/// Folders a size check skips: rebuilt by tools, or never meant for git.
const SKIP: [&str; 10] = [".git", "node_modules", "target", "dist", "build", ".venv", "__pycache__", "Library", "Temp", "obj"];

/// Is a folder too big to put in git on its own (over 20,000 files or 1 GB)?
fn too_big(folder: &Path) -> bool {
    let (mut files, mut bytes) = (0u64, 0u64);
    let mut todo = vec![folder.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(list) = std::fs::read_dir(&dir) else { continue };
        for entry in list.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if !SKIP.iter().any(|s| entry.file_name() == *s) {
                    todo.push(entry.path());
                }
            } else {
                files += 1;
                bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
                if files > 20_000 || bytes > 1 << 30 {
                    return true;
                }
            }
        }
    }
    false
}

/// Make the project folder a git repository with at least one commit, if it isn't one yet.
fn ensure_repo(folder: &Path) -> Result<(), String> {
    if git(folder, &["rev-parse", "--show-toplevel"]).is_err() {
        if too_big(folder) {
            return Err("too big to put in git".into());
        }
        if !folder.join(".gitignore").exists() {
            let _ = std::fs::write(folder.join(".gitignore"), IGNORE);
        }
        git(folder, &["init", "-q"])?;
        let _ = git(folder, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    }
    if git(folder, &["rev-parse", "--verify", "-q", "HEAD"]).is_err() {
        if !save_all(folder, "Starting point")? {
            let named = git(folder, &["config", "user.email"]).is_ok_and(|e| !e.is_empty());
            let mut args: Vec<&str> = if named { vec![] } else { vec!["-c", "user.name=Arcmin", "-c", "user.email=arcmin@localhost"] };
            args.extend(["commit", "--allow-empty", "-q", "-m", "Starting point"]);
            git(folder, &args)?;
        }
    }
    Ok(())
}

fn branch_for(name: &str, helper_id: &str) -> String {
    let clean: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
    let tail: String = helper_id.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("arcmin/{}-{tail}", if clean.is_empty() { "helper" } else { &clean })
}

/// Where a helper's copy lives.
fn place(app: &AppHandle, project: &str, helper_id: &str) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("copies").join(project).join(helper_id))
}

/// Give a newly hired helper their own copy. Returns the folder they work in, or None to share the
/// project folder (no git, or git couldn't make one).
pub fn make(app: &AppHandle, project: &str, folder: &Path, helper_id: &str, name: &str) -> Option<String> {
    if !available() || !folder.is_dir() {
        return None;
    }
    let made = (|| -> Result<String, String> {
        ensure_repo(folder)?;
        // Work not saved yet in the main copy goes into the new copy too.
        save_all(folder, &format!("Saved before {name} joined"))?;
        // The project folder may sit inside a bigger repository: the helper works in the same spot.
        let inside = git(folder, &["rev-parse", "--show-prefix"])?;
        let top = place(app, project, helper_id)?;
        if let Some(parent) = top.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let branch = branch_for(name, helper_id);
        let top_s = top.to_string_lossy().into_owned();
        git(folder, &["worktree", "add", "-q", "-b", &branch, &top_s])?;
        Ok(top.join(inside).to_string_lossy().into_owned())
    })();
    made.ok()
}

/// Make sure a helper's copy is still there (it's recreated from their branch if it was deleted).
pub fn ensure(main: &Path, copy: &Path, name: &str, helper_id: &str) -> Result<(), String> {
    if copy.is_dir() {
        return Ok(());
    }
    let _ = git(main, &["worktree", "prune"]);
    let inside = git(main, &["rev-parse", "--show-prefix"])?;
    let mut top = copy.to_path_buf();
    for _ in Path::new(&inside).components() {
        top.pop();
    }
    git(main, &["worktree", "add", "-q", &top.to_string_lossy(), &branch_for(name, helper_id)])?;
    Ok(())
}

/// What a helper merges to catch up: the main copy's branch, or its commit when no branch is out.
pub fn main_ref(main: &Path) -> Result<String, String> {
    match git(main, &["rev-parse", "--abbrev-ref", "HEAD"])? {
        b if b == "HEAD" => git(main, &["rev-parse", "HEAD"]),
        b => Ok(b),
    }
}

/// Before a helper's turn: bring teammates' work from the main copy into theirs. Err means it
/// clashes with the helper's own changes (nothing is changed then).
pub fn catch_up(main: &Path, copy: &Path) -> Result<(), String> {
    save_all(copy, "Work so far")?;
    let main_ref = main_ref(main)?;
    if git(copy, &["merge", "--no-edit", "-q", &main_ref]).is_err() {
        let _ = git(copy, &["merge", "--abort"]);
        return Err(main_ref);
    }
    Ok(())
}

/// After a helper's turn: save their work and merge it into the main copy. Err means it clashes with
/// a teammate's work (the main copy is left as it was).
pub fn hand_in(main: &Path, copy: &Path, name: &str) -> Result<(), String> {
    save_all(copy, &format!("{name}: work so far"))?;
    let theirs = git(copy, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if git(main, &["merge", "--no-edit", "-q", &theirs]).is_ok() {
        return Ok(());
    }
    let _ = git(main, &["merge", "--abort"]);
    // Unsaved changes right in the project folder (by the user, or a helper working there) can
    // block the merge: save them, then try once more.
    if save_all(main, "Saved changes in the project folder")? && git(main, &["merge", "--no-edit", "-q", &theirs]).is_ok() {
        return Ok(());
    }
    let _ = git(main, &["merge", "--abort"]);
    Err(main_ref(main).unwrap_or_else(|_| "main".into()))
}

/// A helper left: their copy goes (their branch stays, so nothing they did is lost).
pub fn remove(main: &Path, copy: &Path) {
    let inside = git(main, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let mut top = copy.to_path_buf();
    for _ in Path::new(&inside).components() {
        top.pop();
    }
    let _ = save_all(copy, "Work so far");
    let _ = git(main, &["worktree", "remove", "--force", &top.to_string_lossy()]);
}
