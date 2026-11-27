//! Runs the real binary. Nothing here ever reaches Wayland: every run is
//! either headless or stops before connecting, with `WAYLAND_*` removed and
//! `PATH` pointing at a scratch directory of stub commands.

use std::fs::File;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_aliasos-screensaver");

struct Sandbox {
    dir: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let dir = std::env::temp_dir().join(format!("ss-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["bin", "home", "run"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        Sandbox { dir }
    }

    fn stub(&self, name: &str, script: &str) {
        let path = self.dir.join("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .env_clear()
            .env("PATH", self.dir.join("bin"))
            .env("HOME", self.dir.join("home"))
            .env("XDG_RUNTIME_DIR", self.dir.join("run"));
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn effects(sb: &Sandbox) -> Vec<String> {
    let o = sb.run(&["--list-effects"]);
    assert!(o.status.success());
    stdout(&o).lines().map(String::from).collect()
}

#[test]
fn every_effect_runs_headless_to_its_resting_mark() {
    let sb = Sandbox::new("effects");
    let names = effects(&sb);
    assert_eq!(names, ["drift", "sweep", "fall", "unscramble", "ripple", "glow"]);
    let bundled = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mark.txt")).unwrap();
    let glyphs = bundled.chars().filter(|c| !c.is_whitespace()).count();
    for name in &names {
        // 400 steps: longer than any effect, so each ends at rest.
        let o = sb.run(&["--headless", "--effect", name, "--seed", "11", "--frames", "400", "--dump"]);
        assert!(o.status.success(), "{name}: {}", stderr(&o));
        let out = stdout(&o);
        let mut lines = out.lines();
        let summary = lines.next().unwrap();
        assert!(
            summary.starts_with(&format!("effect={name} frames=400 cols=80 rows=24 drawn={glyphs} changed=")),
            "{summary}"
        );
        let changed: u64 = summary.rsplit('=').next().unwrap().parse().unwrap();
        assert!(changed > 0);
        // The dump is the bundled mark, centred.
        let dump: Vec<&str> = lines.collect();
        assert_eq!(dump.len(), 24);
        let drawn: String = dump.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
        let expected: String = bundled.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
        assert_eq!(drawn, expected, "{name}");
    }
}

#[test]
fn headless_is_deterministic_for_a_seed() {
    let sb = Sandbox::new("seed");
    let args = ["--headless", "--seed", "5", "--frames", "90", "--cols", "160", "--rows", "48", "--dump"];
    let a = sb.run(&args);
    let b = sb.run(&args);
    assert!(a.status.success());
    assert_eq!(a.stdout, b.stdout);
    assert!(stdout(&a).contains("cols=160 rows=48"));
}

#[test]
fn custom_input_file() {
    let sb = Sandbox::new("input");
    let path = sb.dir.join("mark.txt");
    std::fs::write(&path, "\tAB\nC  \n").unwrap();
    let o = sb.run(&["--headless", "--input", path.to_str().unwrap(), "--effect", "glow", "--frames", "300"]);
    assert!(o.status.success());
    assert!(stdout(&o).contains("drawn=3 "));

    let o = sb.run(&["--headless", "--input", "/nonexistent/x.txt"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).starts_with("aliasos-screensaver: "));
}

#[test]
fn help_version_and_bad_arguments() {
    let sb = Sandbox::new("args");
    let o = sb.run(&["--help"]);
    assert!(o.status.success());
    assert!(stdout(&o).starts_with("Usage: aliasos-screensaver"));
    let o = sb.run(&["--version"]);
    assert!(o.status.success());
    assert_eq!(stdout(&o).trim(), format!("aliasos-screensaver {}", env!("CARGO_PKG_VERSION")));
    for bad in [&["--nope"][..], &["--effect", "x"], &["--frames"]] {
        let o = sb.run(bad);
        assert_eq!(o.status.code(), Some(2), "{bad:?}");
        assert!(stderr(&o).starts_with("aliasos-screensaver: "));
    }
}

#[test]
fn no_display_suggests_headless() {
    let sb = Sandbox::new("nodisplay");
    let o = sb.run(&["force"]);
    assert_eq!(o.status.code(), Some(1));
    let err = stderr(&o);
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("--headless"), "{err}");
}

#[test]
fn switched_off_exits_1_unless_forced() {
    let sb = Sandbox::new("off");
    sb.stub("aliasos-toggle-enabled", "[ \"$1\" = screensaver-off ] && exit 0; exit 1");
    let o = sb.run(&[]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).is_empty());
    // Forced: gets past the check and stops at the missing display.
    let o = sb.run(&["force"]);
    assert!(stderr(&o).contains("--headless"));

    // Without the command, the toggle file decides.
    let sb = Sandbox::new("offfile");
    let o = sb.run(&[]);
    assert!(stderr(&o).contains("--headless"), "not switched off yet");
    let toggles = sb.dir.join("home/.local/state/aliasos/toggles");
    std::fs::create_dir_all(&toggles).unwrap();
    File::create(toggles.join("screensaver-off")).unwrap();
    assert_eq!(sb.run(&[]).status.code(), Some(1));
}

#[test]
fn locked_session_exits_0() {
    let sb = Sandbox::new("locked");
    sb.stub("aliasos-shell", "[ \"$1 $2\" = \"lock isLocked\" ] && echo true");
    let o = sb.run(&[]);
    assert_eq!(o.status.code(), Some(0));
    assert!(stderr(&o).is_empty());

    sb.stub("aliasos-shell", "echo false");
    let o = sb.run(&[]);
    assert!(stderr(&o).contains("--headless"), "unlocked continues");

    // A shell that hangs counts as unlocked after the 2 s limit.
    sb.stub("aliasos-shell", "exec /bin/sleep 30");
    let t = std::time::Instant::now();
    let o = sb.run(&[]);
    assert!(stderr(&o).contains("--headless"));
    assert!(t.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn second_instance_exits_0() {
    let sb = Sandbox::new("lock");
    let lock = File::create(sb.dir.join("run/aliasos-screensaver.lock")).unwrap();
    lock.try_lock().unwrap();
    let o = sb.run(&["force"]);
    assert_eq!(o.status.code(), Some(0));
    assert!(stderr(&o).is_empty());
    drop(lock);
    let o = sb.run(&["force"]);
    assert_eq!(o.status.code(), Some(1), "lock free again: reaches the display check");
}
