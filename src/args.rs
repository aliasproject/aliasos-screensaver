//! Command-line parsing, by hand.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::effects::Kind;

pub const USAGE: &str = "\
Usage: aliasos-screensaver [force] [options]

  force, --force     Start even if switched off or the session is locked
  --input PATH       Draw this text file instead of the branding mark
  --effect NAME      Run only this effect (see --list-effects)
  --seed N           Seed the random generator, for repeatable runs
  --list-effects     Print the effect names and exit
  --headless         No Wayland: run on an in-memory grid
  --frames N         Headless: simulation steps to run (default 120)
  --cols N           Headless: grid columns (default 80)
  --rows N           Headless: grid rows (default 24)
  --dump             Headless: print the final grid
  -h, --help         Show this help
  --version          Show the version
";

/// Upper bound on headless grid sides; keeps a typo from asking for
/// gigabytes.
const MAX_SIDE: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub force: bool,
    pub input: Option<PathBuf>,
    pub effect: Option<Kind>,
    pub seed: Option<u64>,
    pub headless: bool,
    pub frames: u32,
    pub cols: usize,
    pub rows: usize,
    pub dump: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            force: false,
            input: None,
            effect: None,
            seed: None,
            headless: false,
            frames: 120,
            cols: 80,
            rows: 24,
            dump: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Run(Options),
    Help,
    Version,
    ListEffects,
}

/// Parses everything after the program name. Accepts `--opt value` and
/// `--opt=value`.
pub fn parse<I: IntoIterator<Item = OsString>>(args: I) -> Result<Command, String> {
    let mut opts = Options::default();
    let mut args = args.into_iter();
    while let Some(raw) = args.next() {
        let Some(arg) = raw.to_str() else {
            return Err(format!("unknown argument: {}", raw.to_string_lossy()));
        };
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(OsString::from(v))),
            _ => (arg, None),
        };
        let mut value = |what: &str| -> Result<OsString, String> {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{name} needs {what}"))
        };
        match name {
            "force" | "--force" => opts.force = true,
            "--headless" => opts.headless = true,
            "--dump" => opts.dump = true,
            "-h" | "--help" => return Ok(Command::Help),
            "--version" => return Ok(Command::Version),
            "--list-effects" => return Ok(Command::ListEffects),
            "--input" => opts.input = Some(PathBuf::from(value("a path")?)),
            "--effect" => {
                let v = value("an effect name")?;
                let v = v.to_string_lossy();
                opts.effect = Some(Kind::from_name(&v).ok_or_else(|| {
                    format!("unknown effect: {v} (try --list-effects)")
                })?);
            }
            "--seed" => opts.seed = Some(number(name, &value("a number")?)?),
            "--frames" => {
                let n = number(name, &value("a number")?)?;
                opts.frames = u32::try_from(n).map_err(|_| format!("{name}: too large"))?;
            }
            "--cols" => opts.cols = side(name, &value("a number")?)?,
            "--rows" => opts.rows = side(name, &value("a number")?)?,
            _ => return Err(format!("unknown argument: {arg}")),
        }
        if inline.is_some() && matches!(name, "--force" | "--headless" | "--dump") {
            return Err(format!("{name} takes no value"));
        }
    }
    Ok(Command::Run(opts))
}

fn number(name: &str, v: &OsString) -> Result<u64, String> {
    let s = v.to_string_lossy();
    s.parse::<u64>()
        .map_err(|_| format!("{name}: not a number: {s}"))
}

fn side(name: &str, v: &OsString) -> Result<usize, String> {
    let n = number(name, v)?;
    if n == 0 || n > MAX_SIDE as u64 {
        return Err(format!("{name}: must be 1 to {MAX_SIDE}"));
    }
    Ok(n as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(OsString::from))
    }

    fn run(args: &[&str]) -> Options {
        match p(args) {
            Ok(Command::Run(o)) => o,
            other => panic!("{args:?} gave {other:?}"),
        }
    }

    #[test]
    fn defaults() {
        assert_eq!(run(&[]), Options::default());
        let d = Options::default();
        assert_eq!((d.frames, d.cols, d.rows), (120, 80, 24));
    }

    #[test]
    fn all_options() {
        let o = run(&[
            "force", "--input", "/x.txt", "--effect", "glow", "--seed", "9", "--headless",
            "--frames", "300", "--cols", "160", "--rows=48", "--dump",
        ]);
        assert!(o.force && o.headless && o.dump);
        assert_eq!(o.input, Some(PathBuf::from("/x.txt")));
        assert_eq!(o.effect, Some(Kind::Glow));
        assert_eq!(o.seed, Some(9));
        assert_eq!((o.frames, o.cols, o.rows), (300, 160, 48));
        assert!(run(&["--force"]).force);
        assert_eq!(run(&["--seed=12"]).seed, Some(12));
    }

    #[test]
    fn commands() {
        assert_eq!(p(&["-h"]), Ok(Command::Help));
        assert_eq!(p(&["--help"]), Ok(Command::Help));
        assert_eq!(p(&["--version"]), Ok(Command::Version));
        assert_eq!(p(&["--list-effects"]), Ok(Command::ListEffects));
    }

    #[test]
    fn errors() {
        for bad in [
            &["--bogus"][..],
            &["--effect", "nope"],
            &["--effect"],
            &["--seed", "x"],
            &["--seed", "-1"],
            &["--cols", "0"],
            &["--rows", "100000"],
            &["--frames", "99999999999"],
            &["--headless=yes"],
            &["unforce"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} should fail");
        }
    }
}
