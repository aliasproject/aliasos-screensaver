#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use screensaver::args::{self, Command, Options};
use screensaver::effects::Kind;
use screensaver::mark::Mark;
use screensaver::theme::Palette;
use screensaver::{font, headless, overlay, rng, startup};

fn main() -> ExitCode {
    match args::parse(std::env::args_os().skip(1)) {
        Err(msg) => {
            eprintln!("aliasos-screensaver: {msg}");
            eprintln!("Try 'aliasos-screensaver --help'.");
            ExitCode::from(2)
        }
        Ok(Command::Help) => {
            print!("{}", args::USAGE);
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("aliasos-screensaver {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(Command::ListEffects) => {
            for k in Kind::ALL {
                println!("{}", k.name());
            }
            ExitCode::SUCCESS
        }
        Ok(Command::Run(opts)) => match run(&opts) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("aliasos-screensaver: {msg}");
                ExitCode::FAILURE
            }
        },
    }
}

fn run(opts: &Options) -> Result<ExitCode, String> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let under_home = |rel: &str| home.as_ref().map(|h| h.join(rel));

    let palette = under_home(".local/state/aliasos/current/theme/colors.toml")
        .map(|p| Palette::load(&p))
        .unwrap_or_default();
    let branding = under_home(".config/aliasos/branding/screensaver.txt");
    let mark = Mark::load(opts.input.as_deref(), branding.as_deref())?;
    let seed = opts.seed.unwrap_or_else(rng::seed_from_clock);

    if opts.headless {
        let (summary, scene) =
            headless::run(opts.cols, opts.rows, opts.frames, seed, opts.effect, &mark, &palette);
        println!("{summary}");
        if opts.dump {
            print!("{}", scene.grid().text());
        }
        return Ok(ExitCode::SUCCESS);
    }

    // Held until we exit; a second screensaver leaves quietly.
    let Some(_lock) = startup::acquire_lock(&startup::lock_path())? else {
        return Ok(ExitCode::SUCCESS);
    };
    // fc-match takes a few milliseconds; find and load the font while the
    // checks below run their own commands.
    let ghostty = under_home(".config/ghostty/config");
    let font_job = std::thread::spawn(move || {
        let path = font::find(ghostty.as_deref())?;
        // A missing or broken font is not fatal: the mark is drawn from shapes.
        font::load(&path).map_err(|e| eprintln!("aliasos-screensaver: {e}")).ok()
    });

    if !opts.force {
        if startup::switched_off(home.as_deref()) {
            return Ok(ExitCode::FAILURE);
        }
        if startup::session_locked() {
            return Ok(ExitCode::SUCCESS);
        }
    }
    let has_display = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
    if !has_display {
        return Err("no Wayland display (WAYLAND_DISPLAY is not set); use --headless to run without one".into());
    }

    let font = font_job.join().ok().flatten().map(Rc::new);

    let _cursor = startup::CursorGuard::hide();
    overlay::run(overlay::Config { mark, palette, font, pinned: opts.effect, seed })?;
    Ok(ExitCode::SUCCESS)
}
