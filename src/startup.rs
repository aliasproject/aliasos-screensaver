//! The checks before the overlay starts, and the cursor guard.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Finds an executable on `PATH`.
pub fn which(cmd: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(cmd))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// `$XDG_RUNTIME_DIR`, or `/tmp` when it is unset or empty.
pub fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// Where the single-instance lock lives.
pub fn lock_path() -> PathBuf {
    runtime_dir().join("aliasos-screensaver.lock")
}

/// Whether an idle lock is on its way. `aliasos-system-lock` writes a note,
/// `aliasos-lock-pending.<pid>` in the runtime directory, whose first line is
/// the time in epoch milliseconds by which the lock will be up, and removes
/// it once the lock is secure. While any note's time is still ahead, input
/// must not close the screensaver, or it would show the unlocked desktop
/// until the lock lands. A note that can't be read, or doesn't hold a plain
/// number, is ignored.
pub fn lock_pending(dir: &Path, now_ms: u128) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        e.file_name().to_str().is_some_and(|n| n.starts_with("aliasos-lock-pending."))
            && std::fs::read_to_string(e.path()).is_ok_and(|text| {
                let line = text.lines().next().unwrap_or("").trim();
                !line.is_empty()
                    && line.bytes().all(|b| b.is_ascii_digit())
                    && line.parse::<u128>().is_ok_and(|deadline| now_ms < deadline)
            })
    })
}

/// Now, in epoch milliseconds.
pub fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// Takes the exclusive lock. `Ok(None)` means another screensaver holds it.
/// The lock lasts as long as the returned file is open.
pub fn acquire_lock(path: &Path) -> Result<Option<File>, String> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(format!("cannot lock {}: {e}", path.display())),
    }
}

/// Runs a command with a time limit. Returns its exit success and stdout,
/// or `None` if it could not start or ran too long (then it is killed).
pub fn run_with_timeout(cmd: &Path, args: &[&str], limit: Duration) -> Option<(bool, String)> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let status = wait_with_timeout(&mut child, limit)?;
    let mut out = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut out);
    }
    Some((status, out))
}

fn wait_with_timeout(child: &mut Child, limit: Duration) -> Option<bool> {
    let deadline = Instant::now() + limit;
    // Short sleeps first: these commands usually answer within a few ms.
    let mut nap = Duration::from_millis(1);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(nap);
                nap = (nap * 2).min(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Whether the user switched the screensaver off.
pub fn switched_off(home: Option<&Path>) -> bool {
    if let Some(cmd) = which("aliasos-toggle-enabled") {
        return run_with_timeout(&cmd, &["screensaver-off"], Duration::from_secs(2))
            .is_some_and(|(ok, _)| ok);
    }
    home.is_some_and(|h| h.join(".local/state/aliasos/toggles/screensaver-off").exists())
}

/// Whether the session is locked. Any failure counts as "not locked" so a
/// broken shell never stops the screensaver.
pub fn session_locked() -> bool {
    let Some(cmd) = which("aliasos-shell") else {
        return false;
    };
    run_with_timeout(&cmd, &["lock", "isLocked"], Duration::from_secs(2))
        .is_some_and(|(ok, out)| ok && out.trim() == "true")
}

static CURSOR_HIDDEN: AtomicBool = AtomicBool::new(false);

fn set_cursor_invisible(invisible: bool) {
    if let Some(cmd) = which("hyprctl") {
        let expr = format!("hl.config({{ cursor = {{ invisible = {invisible} }} }})");
        let _ = run_with_timeout(&cmd, &["eval", &expr], Duration::from_secs(1));
    }
}

/// Shows the cursor again, once, if we hid it.
pub fn restore_cursor() {
    if CURSOR_HIDDEN.swap(false, Ordering::SeqCst) {
        set_cursor_invisible(false);
    }
}

/// Hides the pointer for as long as it lives. Dropping it, or a panic
/// anywhere, brings the pointer back.
pub struct CursorGuard(());

impl CursorGuard {
    pub fn hide() -> CursorGuard {
        // The release build aborts on panic, so drop guards would not run;
        // the hook does the restore before the abort.
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_cursor();
            default_hook(info);
        }));
        if which("hyprctl").is_some() {
            CURSOR_HIDDEN.store(true, Ordering::SeqCst);
            set_cursor_invisible(true);
        }
        CursorGuard(())
    }
}

impl Drop for CursorGuard {
    fn drop(&mut self) {
        restore_cursor();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_lock_holds_input_until_its_deadline() {
        let dir = std::env::temp_dir().join(format!("ss-pending-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!lock_pending(&dir, 1_000), "no note, nothing pending");

        std::fs::write(dir.join("aliasos-lock-pending.42"), "2000\n").unwrap();
        assert!(lock_pending(&dir, 1_000), "a deadline ahead holds");
        assert!(!lock_pending(&dir, 2_000), "a deadline reached doesn't");

        // Any note with a deadline ahead holds, whatever the others say.
        std::fs::write(dir.join("aliasos-lock-pending.43"), "500\n").unwrap();
        assert!(lock_pending(&dir, 1_000));

        // Notes that aren't plain numbers, and other files, are ignored.
        std::fs::remove_file(dir.join("aliasos-lock-pending.42")).unwrap();
        std::fs::write(dir.join("aliasos-lock-pending.44"), "-9000\n").unwrap();
        std::fs::write(dir.join("aliasos-lock-pending.45"), "").unwrap();
        std::fs::write(dir.join("aliasos-lock-pending.46"), "soon\n").unwrap();
        std::fs::write(dir.join("other-lock-pending.47"), "9000\n").unwrap();
        assert!(!lock_pending(&dir, 1_000));

        // Padding around the number is fine, as in the shell's `read`.
        std::fs::write(dir.join("aliasos-lock-pending.48"), "  3000  \nextra\n").unwrap();
        assert!(lock_pending(&dir, 1_000));

        assert!(!lock_pending(&dir.join("missing"), 1_000), "no directory, nothing pending");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lock_is_exclusive() {
        let path = std::env::temp_dir().join(format!("ss-lock-test-{}", std::process::id()));
        let first = acquire_lock(&path).unwrap();
        assert!(first.is_some());
        assert!(acquire_lock(&path).unwrap().is_none());
        drop(first);
        assert!(acquire_lock(&path).unwrap().is_some());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn timeout_kills_slow_commands() {
        let sleep = which("sleep").expect("sleep on PATH");
        let t = Instant::now();
        assert!(run_with_timeout(&sleep, &["5"], Duration::from_millis(100)).is_none());
        assert!(t.elapsed() < Duration::from_secs(2));
        let echo = which("echo").expect("echo on PATH");
        let (ok, out) = run_with_timeout(&echo, &["true"], Duration::from_secs(2)).unwrap();
        assert!(ok);
        assert_eq!(out.trim(), "true");
    }

    #[test]
    fn switched_off_file_without_command() {
        // Only meaningful when the command is absent from the test PATH.
        if which("aliasos-toggle-enabled").is_some() {
            return;
        }
        let home = std::env::temp_dir().join(format!("ss-home-test-{}", std::process::id()));
        assert!(!switched_off(Some(&home)));
        let dir = home.join(".local/state/aliasos/toggles");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("screensaver-off"), "").unwrap();
        assert!(switched_off(Some(&home)));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
