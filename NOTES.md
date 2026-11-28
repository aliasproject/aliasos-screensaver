# Notes: choices where the design brief left room

Each item is the simplest reading that keeps the design brief's intent.

## Timing and the show loop

- **Rest wake-up.** The 8 second rest has no running timer, but something has
  to start the next effect, so one one-shot timer is scheduled for the end of
  the rest. Nothing else wakes the process.
- **Fixed durations.** Each effect has a fixed length in steps, the same on
  every grid size: drift 210, sweep 216, fall 213, unscramble 204, ripple 198,
  glow 210 (3.3 to 3.6 s). All displays share one timeline; a display that
  appears mid-effect replays the steps so far and joins in step.
- **Catching up.** If the process stalls, up to 6 steps run at once; after a
  longer stall the effect slows down instead of racing through the backlog.
- **Arming.** The 250 ms starts at the first frame callback on any display
  (the compositor's signal that a frame is on screen).
- **Displays off.** If no frame callbacks arrive (displays asleep), the
  effects still step at 60 Hz while animating, drawing nothing, and rest as
  usual. Each step costs about 1 to 4 µs.

## Effects

- **drift:** 2.5 s glide, start delays 0 to 1 s, ease-out cubic; the colour
  follows the eased progress from `color8` to rest.
- **sweep:** the band crosses the mark's width (plus its own width), not the
  whole screen, over 3 s, and is drawn as full-block `accent` cells over the
  mark's rows only. Cells cool for 0.6 s behind it.
- **fall:** column release times are spread over 2.5 s whatever the mark's
  width, plus 0 to 6 steps of jitter; the drop takes 0.75 s with distance
  growing as time squared, and the bounce is one row over 0.2 s. Characters
  keep their resting colours while falling.
- **unscramble:** scrambled glyphs are drawn in `color8` and change every 3
  to 6 steps. After the 150 ms flash the colour fades to rest over 0.25 s.
- **ripple:** only mark cells light up. Distance counts rows double, since
  cells are about twice as tall as wide, so the ring looks round. Cells cool
  over 0.8 s.
- **glow:** the diagonal is `x + 2y` (45 degrees on screen); the highlight is
  a smoothstep falloff towards `foreground`; after two 1.5 s passes the mark
  fades from `color8` to rest over 0.5 s.
- **Rainbow by distance:** `color1`..`color6` are interpolated in order.

## Defaults the design brief did not give

- `color8` defaults to `#4A5160`; `color1`..`color6` default to an even walk
  round the colour wheel: `#E5606A #E8A04F #D9CF5A #6CCB7A #5AA7E0 #A77FE0`.

## Mark loading

- Besides tabs and trailing whitespace, blank lines above and below the mark
  and indentation shared by every line are trimmed, so the block centres on
  what is drawn.
- An empty `--input` file falls back to the bundled mark, like an empty
  branding file. An unreadable `--input` is an error (exit 1); an unreadable
  branding file is ignored.
- Parts of a mark that do not fit the grid are not drawn.

## Command line

- `--opt=value` works as well as `--opt value`.
- `--frames`, `--cols`, `--rows` and `--dump` are accepted without
  `--headless` and ignored.
- Grid sides are limited to 1..=10000.
- Headless `effect=` names the first effect; longer runs rest 8 s (480 steps)
  and continue with the next effect, as the overlay does.
- Switched off without `force` exits 1 without printing anything: it is an
  expected state, not an error.
- `aliasos-toggle-enabled` gets the same 2 second limit as `aliasos-shell`.

## Input

- Keys and buttons dismiss on press, not release, so releasing the shortcut
  that started the screensaver does not close it.
- Touch dismisses on down or motion.
- A pending idle lock holds every kind of input, not only keys: the mouse and
  touch would show the unlocked desktop just the same. Notes are read on each
  dismissing event, from tmpfs, so there is no timer and no cost at rest. A
  note whose first line isn't a plain number is ignored, as the lock's own
  shell check does.
- Besides `hyprctl`, the pointer is hidden over our surfaces with
  `wl_pointer.set_cursor(null)`, which works on any compositor.

## Rendering

- **Font.** `fontdue` (allowed by the design brief) preprocesses every glyph at load:
  44 ms for the JetBrains Mono Nerd Font. The program instead reads outlines
  on demand with `ttf-parser` and rasterises them with its own small
  coverage rasteriser (`src/raster.rs`): 0.5 ms to load. The font is found
  and loaded on a thread while the startup checks run. With no font at all,
  the mark still draws (it is all shapes) and other glyphs show as a small
  centred square.
- **Cells.** A cell is 16 logical pixels wide (1920 / 120) times the scale,
  rounded to whole pixels; its height is the font's line height. The grid is
  whole cells, centred, with background margins.
- **Block shapes.** Rectangular block elements are sampled at pixel centres
  so their edges snap to whole pixels and halves meet exactly; the triangles
  are 8x8 supersampled. Shades are flat 25/50/75% coverage.
- **Buffers.** XRGB8888 with alpha bytes set to 0xFF. Each of the two buffers
  tracks which cells it is missing since it was last drawn; the surface
  tracks what changed since the last commit for damage. Damage is merged to
  at most 32 rectangles: row runs, then one span per row, then the bounding
  box.
- **Allocation.** Our code allocates nothing per frame. `wayland-client`
  does allocate inside the library for each frame callback, because every
  callback is a new protocol object with its own data.

## Benchmark

- Renderer figures use a 3840x2160 buffer with 12x24 px cells, which gives
  the design brief's 320x90 grid. "paint changed" is the mean time to repaint one
  simulation step's changed cells, over steps that changed something.
- The counting allocator needs `unsafe impl GlobalAlloc`; that is the only
  `unsafe` in the project and it lives in the bench binary. The library and
  program are `#![forbid(unsafe_code)]`.

## Not verified here

- Overlay (Wayland) mode compiles and passes clippy, and its decision logic
  (pacing, step scheduling, arming) is unit tested, but it was never run: the
  build machine is a live desktop and the brief forbids starting the overlay
  there. A first run in a nested headless compositor (with `hyprctl` and the
  `aliasos-*` commands stubbed on `PATH`) is the next step.
