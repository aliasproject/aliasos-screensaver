//! `make benchmark`: simulation and rasteriser costs per effect and size.
//!
//! Plain `main`, no harness. A counting global allocator measures effect
//! state size and proves the steady state allocates nothing: the run fails
//! if any simulation step or cell repaint allocates.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::hint::black_box;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use screensaver::effects::{self, Kind};
use screensaver::mark::Mark;
use screensaver::render::{CellMetrics, Placement, Renderer};
use screensaver::scene::Scene;
use screensaver::theme::Palette;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);

struct Counting;

// Implementing GlobalAlloc is unsafe by definition: this is the one place
// the project needs `unsafe`, and it only forwards to the system allocator
// while keeping counts. It lives in the bench binary, not the program.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        CURRENT.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            CURRENT.fetch_sub(layout.size(), Relaxed);
            grew(new_size);
        }
        p
    }
}

fn grew(size: usize) {
    ALLOCS.fetch_add(1, Relaxed);
    let now = CURRENT.fetch_add(size, Relaxed) + size;
    PEAK.fetch_max(now, Relaxed);
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const SIZES: [(usize, usize); 3] = [(80, 24), (160, 48), (320, 90)];
/// 3840x2160 split into 320x90 cells.
const UHD: (usize, usize, usize, usize) = (3840, 2160, 12, 24);
const FULL_REDRAWS: u32 = 20;

struct Row {
    effect: &'static str,
    cols: usize,
    rows: usize,
    steps: usize,
    step_mean_ns: f64,
    step_p99_ns: u64,
    changed_per_step: f64,
    state_bytes: usize,
    step_allocs: usize,
    paint: Option<Paint>,
}

struct Paint {
    changed_frame_ns: f64,
    full_frame_ns: f64,
    allocs: usize,
}

fn main() {
    let mark = Mark::bundled();
    let palette = Palette::default();
    let startup = Startup::measure();
    let font = startup.font.clone();

    let mut rows = Vec::new();
    for kind in Kind::ALL {
        for (cols, nrows) in SIZES {
            rows.push(measure(kind, cols, nrows, &mark, &palette, font.clone()));
        }
    }

    print_table(&rows, font.is_some());
    startup.print();
    let json = to_json(&rows, &startup);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/bench.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    println!("\nwrote {}", path.display());

    let leaks: Vec<_> = rows
        .iter()
        .filter(|r| r.step_allocs > 0 || r.paint.as_ref().is_some_and(|p| p.allocs > 0))
        .collect();
    if !leaks.is_empty() {
        for r in leaks {
            eprintln!("FAIL: {} {}x{} allocates in steady state", r.effect, r.cols, r.rows);
        }
        std::process::exit(1);
    }
}

fn measure(kind: Kind, cols: usize, rows: usize, mark: &Mark, pal: &Palette, font: Option<Rc<screensaver::font::Font>>) -> Row {
    let mut scene = Scene::new(cols, rows, mark, pal);
    let steps = (kind.duration() + effects::STEPS_PER_SECOND) as usize;
    let mut times: Vec<u64> = Vec::with_capacity(steps);
    let mut changed_lists: Vec<Vec<u32>> = Vec::with_capacity(steps);

    let base = CURRENT.load(Relaxed);
    PEAK.store(base, Relaxed);
    scene.start(kind, 1234);
    let state_bytes = PEAK.load(Relaxed) - base;

    // Warm-up run so the timed one sees warm caches.
    for _ in 0..steps {
        black_box(scene.step());
    }
    scene.start(kind, 1234);

    let mut total_changed = 0usize;
    let mut step_allocs = 0usize;
    for _ in 0..steps {
        let a0 = ALLOCS.load(Relaxed);
        let t = Instant::now();
        black_box(scene.step());
        let ns = t.elapsed().as_nanos() as u64;
        step_allocs += ALLOCS.load(Relaxed) - a0;
        times.push(ns);
        total_changed += scene.grid().changed().len();
        if (cols, rows) == (320, 90) {
            changed_lists.push(scene.grid().changed().to_vec());
        }
    }
    let step_mean_ns = times.iter().sum::<u64>() as f64 / steps as f64;
    times.sort_unstable();
    let step_p99_ns = times[((steps as f64 * 0.99).ceil() as usize).min(steps) - 1];

    let paint = ((cols, rows) == (320, 90)).then(|| paint(kind, mark, pal, font, &changed_lists));

    Row {
        effect: kind.name(),
        cols,
        rows,
        steps,
        step_mean_ns,
        step_p99_ns,
        changed_per_step: total_changed as f64 / steps as f64,
        state_bytes,
        step_allocs,
        paint,
    }
}

/// Replays the effect at 4K, painting each step's changed cells, then
/// times full redraws of the final grid.
fn paint(kind: Kind, mark: &Mark, pal: &Palette, font: Option<Rc<screensaver::font::Font>>, changed: &[Vec<u32>]) -> Paint {
    let (w, h, cw, ch) = UHD;
    let metrics = CellMetrics::fixed(font.as_deref(), cw, ch);
    let place = Placement::fit(w, h, &metrics);
    assert_eq!((place.cols, place.rows), (320, 90));
    let mut renderer = Renderer::new(font, metrics, pal.background);
    renderer.warm(mark.chars().chain(effects::unscramble_pool()).chain(['█']));
    let mut buf = vec![[0u8; 4]; w * h];
    let mut scene = Scene::new(place.cols, place.rows, mark, pal);
    scene.start(kind, 1234);

    let mut total = 0u128;
    let mut frames = 0u32;
    let mut allocs = 0usize;
    for list in changed {
        scene.step();
        if list.is_empty() {
            continue;
        }
        let a0 = ALLOCS.load(Relaxed);
        let t = Instant::now();
        renderer.paint_list(&mut buf, w, &place, scene.grid(), list);
        total += t.elapsed().as_nanos();
        allocs += ALLOCS.load(Relaxed) - a0;
        frames += 1;
        black_box(&buf);
    }

    let t = Instant::now();
    for _ in 0..FULL_REDRAWS {
        renderer.paint_all(&mut buf, w, &place, scene.grid());
        black_box(&buf);
    }
    let full = t.elapsed().as_nanos() as f64 / f64::from(FULL_REDRAWS);

    Paint {
        changed_frame_ns: if frames == 0 { 0.0 } else { total as f64 / f64::from(frames) },
        full_frame_ns: full,
        allocs,
    }
}

/// One-off costs before the first frame that this program controls.
struct Startup {
    font: Option<Rc<screensaver::font::Font>>,
    find_us: f64,
    load_us: f64,
    warm_us: f64,
}

impl Startup {
    fn measure() -> Startup {
        let t = Instant::now();
        let path = screensaver::font::find(None);
        let find_us = t.elapsed().as_secs_f64() * 1e6;
        let t = Instant::now();
        let font = path.and_then(|p| screensaver::font::load(&p).ok()).map(Rc::new);
        let load_us = t.elapsed().as_secs_f64() * 1e6;
        // Glyph masks for one 4K display at 1.5x (24 px wide cells).
        let metrics = CellMetrics::for_scale(font.as_deref(), 1.5);
        let t = Instant::now();
        let mut r = Renderer::new(font.clone(), metrics, Palette::default().background);
        r.warm(Mark::bundled().chars().chain(effects::unscramble_pool()).chain(['█']));
        let warm_us = t.elapsed().as_secs_f64() * 1e6;
        black_box(&r);
        Startup { font, find_us, load_us, warm_us }
    }

    fn print(&self) {
        println!(
            "\nstartup: fc-match {:.0} us, font load {:.0} us, glyph cache warm-up {:.0} us (1.5x scale)",
            self.find_us, self.load_us, self.warm_us
        );
    }
}

fn print_table(rows: &[Row], has_font: bool) {
    println!(
        "aliasos-screensaver benchmark ({} steps/s; renderer at 3840x2160, 12x24 px cells{})\n",
        effects::STEPS_PER_SECOND,
        if has_font { "" } else { ", no font found" }
    );
    println!(
        "{:<11} {:>7} {:>6} {:>11} {:>10} {:>9} {:>11} {:>7} {:>13} {:>13}",
        "effect", "grid", "steps", "step mean", "step p99", "changed", "state", "allocs", "paint changed", "paint full"
    );
    println!(
        "{:<11} {:>7} {:>6} {:>11} {:>10} {:>9} {:>11} {:>7} {:>13} {:>13}",
        "", "", "", "ns", "ns", "per step", "bytes", "steady", "ns/frame", "ns/frame"
    );
    for r in rows {
        let (pc, pf) = match &r.paint {
            Some(p) => (format!("{:.0}", p.changed_frame_ns), format!("{:.0}", p.full_frame_ns)),
            None => ("-".into(), "-".into()),
        };
        let allocs = r.step_allocs + r.paint.as_ref().map_or(0, |p| p.allocs);
        println!(
            "{:<11} {:>7} {:>6} {:>11.0} {:>10} {:>9.1} {:>11} {:>7} {:>13} {:>13}",
            r.effect,
            format!("{}x{}", r.cols, r.rows),
            r.steps,
            r.step_mean_ns,
            r.step_p99_ns,
            r.changed_per_step,
            r.state_bytes,
            allocs,
            pc,
            pf
        );
    }
}

fn to_json(rows: &[Row], st: &Startup) -> String {
    let mut s = String::from("{\n  \"steps_per_second\": 60,\n  \"renderer\": {\"width\": 3840, \"height\": 2160, \"cell_width\": 12, \"cell_height\": 24},\n");
    let _ = writeln!(
        s,
        "  \"startup\": {{\"font_found\": {}, \"font_find_us\": {:.0}, \"font_load_us\": {:.0}, \"glyph_warm_us\": {:.0}}},",
        st.font.is_some(),
        st.find_us,
        st.load_us,
        st.warm_us
    );
    s.push_str("  \"results\": [\n");
    for (i, r) in rows.iter().enumerate() {
        let paint = match &r.paint {
            Some(p) => format!(
                "{{\"changed_frame_ns\": {:.0}, \"full_frame_ns\": {:.0}, \"allocations\": {}}}",
                p.changed_frame_ns, p.full_frame_ns, p.allocs
            ),
            None => "null".into(),
        };
        let _ = writeln!(
            s,
            "    {{\"effect\": \"{}\", \"cols\": {}, \"rows\": {}, \"steps\": {}, \"step_mean_ns\": {:.1}, \"step_p99_ns\": {}, \"changed_per_step\": {:.2}, \"state_bytes\": {}, \"step_allocations\": {}, \"paint\": {}}}{}",
            r.effect,
            r.cols,
            r.rows,
            r.steps,
            r.step_mean_ns,
            r.step_p99_ns,
            r.changed_per_step,
            r.state_bytes,
            r.step_allocs,
            paint,
            if i + 1 < rows.len() { "," } else { "" }
        );
    }
    s.push_str("  ]\n}\n");
    s
}
