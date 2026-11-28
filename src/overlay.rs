//! Overlay mode: one wlr-layer-shell surface per display, software-rendered
//! into shared-memory buffers.
//!
//! The process is event driven. A timer runs only while an effect animates;
//! frames are drawn only when the effect changed something, the display's
//! previous frame callback has arrived and a buffer is free. When the mark
//! rests, nothing is scheduled but one wake-up for the next effect.

use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface, wl_touch,
};
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle, WEnum};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1,
    wp_fractional_scale_v1::WpFractionalScaleV1,
};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};

use crate::bits::BitSet;
use crate::effects::Kind;
use crate::mark::Mark;
use crate::pacing::{self, SurfaceState};
use crate::render::{self, CellMetrics, PixelRect, Placement, Renderer};
use crate::rng::Rng;
use crate::scene::{REST_STEPS, Scene};
use crate::startup;
use crate::theme::Palette;

const NAMESPACE: &str = "org.aliasos.screensaver";

pub struct Config {
    pub mark: Mark,
    pub palette: Palette,
    pub font: Option<Rc<crate::font::Font>>,
    pub pinned: Option<Kind>,
    pub seed: u64,
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    /// No display configured yet; the first effect starts with the first.
    Waiting,
    Animating { kind: Kind, seed: u64, start: Instant, done: u32 },
    Resting,
}

/// Everything sized to a surface's pixel size; rebuilt only when that or
/// the scale changes.
struct View {
    width: usize,
    height: usize,
    scale: f32,
    pool: SlotPool,
    buffers: [Buffer; 2],
    next: usize,
    renderer: Renderer,
    place: Placement,
    scene: Scene,
    /// Cells each buffer is missing since it was last drawn into.
    stale: [BitSet; 2],
    /// The buffer has never been drawn at this size.
    blank: [bool; 2],
    /// Cells changed since the last commit, for damage.
    damage: BitSet,
    damage_all: bool,
    changed: bool,
}

impl View {
    fn step(&mut self) {
        self.scene.step();
        let changed = self.scene.grid().changed();
        if changed.is_empty() {
            return;
        }
        for &i in changed {
            let i = i as usize;
            self.stale[0].insert(i);
            self.stale[1].insert(i);
            self.damage.insert(i);
        }
        self.changed = true;
    }
}

struct Surf {
    output: wl_output::WlOutput,
    fractional: Option<WpFractionalScaleV1>,
    viewport: Option<WpViewport>,
    view: Option<View>,
    layer: LayerSurface,
    logical: (u32, u32),
    int_scale: i32,
    /// Preferred scale from wp_fractional_scale_v1, in 120ths.
    frac_scale: Option<u32>,
    configured: bool,
    frame_pending: bool,
}

impl Drop for Surf {
    fn drop(&mut self) {
        // These must go before the wl_surface, which `layer` destroys.
        if let Some(f) = self.fractional.take() {
            f.destroy();
        }
        if let Some(v) = self.viewport.take() {
            v.destroy();
        }
    }
}

enum Input {
    Keyboard(wl_keyboard::WlKeyboard),
    Pointer(wl_pointer::WlPointer),
    Touch(wl_touch::WlTouch),
}

impl Input {
    fn release(self) {
        // `release` exists from wl_seat version 3 (keyboard, pointer) and 3
        // (touch); older objects are simply dropped.
        match self {
            Input::Keyboard(k) if k.version() >= 3 => k.release(),
            Input::Pointer(p) if p.version() >= 3 => p.release(),
            Input::Touch(t) if t.version() >= 3 => t.release(),
            _ => {}
        }
    }
}

struct App {
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    fractional: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,

    surfaces: Vec<Surf>,
    inputs: Vec<(wl_seat::WlSeat, Capability, Input)>,

    cfg: Config,
    rng: Rng,
    phase: Phase,
    previous: Option<Kind>,
    first_shown: Option<Instant>,
    rects: Vec<PixelRect>,
    exit: bool,
}

/// User data for the objects we dispatch ourselves.
struct Global;
struct Keyboard;
struct Pointer;
struct Touch;
struct Fractional(wl_surface::WlSurface);

pub fn run(cfg: Config) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("cannot connect to Wayland: {e}"))?;
    let (globals, queue) =
        registry_queue_init::<App>(&conn).map_err(|e| format!("Wayland registry: {e}"))?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<'static, App> =
        EventLoop::try_new().map_err(|e| format!("event loop: {e}"))?;
    let handle = event_loop.handle();
    WaylandSource::new(conn, queue)
        .insert(handle.clone())
        .map_err(|e| format!("event loop: {e}"))?;

    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor: {e}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .map_err(|e| format!("the compositor has no wlr-layer-shell: {e}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm: {e}"))?;
    // Fractional scaling needs both; without either, fall back to integer
    // buffer scale.
    let fractional = globals.bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, Global).ok();
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, Global).ok();

    // Signals arrive on a self-pipe so the handler itself only writes a
    // byte; the event loop does the rest like any other event.
    let (sig_rx, sig_tx) = UnixStream::pair().map_err(|e| format!("signal pipe: {e}"))?;
    sig_rx.set_nonblocking(true).map_err(|e| format!("signal pipe: {e}"))?;
    for sig in [
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGHUP,
        signal_hook::consts::SIGQUIT,
    ] {
        let tx = sig_tx.try_clone().map_err(|e| format!("signal pipe: {e}"))?;
        signal_hook::low_level::pipe::register(sig, tx).map_err(|e| format!("signal {sig}: {e}"))?;
    }
    handle
        .insert_source(Generic::new(sig_rx, Interest::READ, Mode::Level), |_, _, app: &mut App| {
            app.exit = true;
            Ok(PostAction::Remove)
        })
        .map_err(|e| format!("event loop: {e}"))?;

    let mut app = App {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        seats: SeatState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,
        fractional,
        viewporter,
        qh,
        handle,
        surfaces: Vec::new(),
        inputs: Vec::new(),
        rng: Rng::new(cfg.seed),
        cfg,
        phase: Phase::Waiting,
        previous: None,
        first_shown: None,
        rects: Vec::with_capacity(render::MAX_RECTS),
        exit: false,
    };

    let signal = event_loop.get_signal();
    event_loop
        .run(None, &mut app, |app| {
            if app.exit {
                signal.stop();
            } else {
                app.draw_all();
            }
        })
        .map_err(|e| format!("Wayland: {e}"))?;
    Ok(())
}

impl App {
    fn index_of(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.surfaces.iter().position(|s| s.layer.wl_surface() == surface)
    }

    fn add_output(&mut self, output: wl_output::WlOutput) {
        let surface = self.compositor.create_surface(&self.qh);
        if let Ok(region) = Region::new(&self.compositor) {
            region.add(0, 0, i32::MAX, i32::MAX);
            surface.set_opaque_region(Some(region.wl_region()));
        }
        let (fractional, viewport) = match (&self.fractional, &self.viewporter) {
            (Some(f), Some(v)) => (
                Some(f.get_fractional_scale(&surface, &self.qh, Fractional(surface.clone()))),
                Some(v.get_viewport(&surface, &self.qh, Global)),
            ),
            _ => (None, None),
        };
        let int_scale = self.outputs.info(&output).map_or(1, |i| i.scale_factor.max(1));
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some(NAMESPACE),
            Some(&output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.set_size(0, 0);
        // The first commit carries no buffer; the compositor answers with a
        // configure that gives the size.
        layer.commit();
        self.surfaces.push(Surf {
            output,
            fractional,
            viewport,
            view: None,
            layer,
            logical: (0, 0),
            int_scale,
            frac_scale: None,
            configured: false,
            frame_pending: false,
        });
    }

    /// Makes the surface's buffers, renderer and scene match its current
    /// size and scale, if they do not already.
    fn rebuild(&mut self, idx: usize) {
        let s = &mut self.surfaces[idx];
        if !s.configured {
            return;
        }
        let (lw, lh) = s.logical;
        let (scale, width, height) = match (s.frac_scale, &s.viewport) {
            (Some(f), Some(_)) => {
                let scale = f as f32 / 120.0;
                // Rounded as the fractional-scale protocol asks.
                let px = |l: u32| ((l as u64 * f as u64 + 60) / 120).max(1) as usize;
                (scale, px(lw), px(lh))
            }
            _ => {
                let n = s.int_scale.max(1) as usize;
                (n as f32, lw as usize * n, lh as usize * n)
            }
        };
        if let Some(v) = &s.view
            && v.width == width
            && v.height == height
            && v.scale == scale
        {
            return;
        }

        let stride = width * 4;
        let mut pool = match SlotPool::new(stride * height * 2, &self.shm) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("aliasos-screensaver: cannot allocate buffers: {e}");
                self.exit = true;
                return;
            }
        };
        let mut make = || {
            pool.create_buffer(width as i32, height as i32, stride as i32, wl_shm::Format::Xrgb8888)
                .map(|(b, _)| b)
        };
        let (a, b) = match (make(), make()) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("aliasos-screensaver: cannot allocate buffers: {e}");
                self.exit = true;
                return;
            }
        };

        let metrics = CellMetrics::for_scale(self.cfg.font.as_deref(), scale);
        let place = Placement::fit(width, height, &metrics);
        let mut renderer = Renderer::new(self.cfg.font.clone(), metrics, self.cfg.palette.background);
        renderer.warm(
            self.cfg
                .mark
                .chars()
                .chain(crate::effects::unscramble_pool())
                .chain(['█']),
        );
        let mut scene = Scene::new(place.cols, place.rows, &self.cfg.mark, &self.cfg.palette);
        match self.phase {
            Phase::Waiting => {}
            Phase::Animating { kind, seed, done, .. } => {
                // A display that joins mid-effect catches up to the others.
                scene.start(kind, seed);
                for _ in 0..done {
                    scene.step();
                }
            }
            Phase::Resting => scene.show_rest(),
        }
        let cells = place.cols * place.rows;

        let surface = s.layer.wl_surface();
        match &s.viewport {
            Some(vp) if s.frac_scale.is_some() => {
                surface.set_buffer_scale(1);
                vp.set_destination(lw as i32, lh as i32);
            }
            _ => surface.set_buffer_scale(s.int_scale.max(1)),
        }

        s.view = Some(View {
            width,
            height,
            scale,
            pool,
            buffers: [a, b],
            next: 0,
            renderer,
            place,
            scene,
            stale: [BitSet::new(cells), BitSet::new(cells)],
            blank: [true, true],
            damage: BitSet::new(cells),
            damage_all: true,
            changed: true,
        });
    }

    fn start_effect(&mut self) {
        let kind = Kind::pick(&mut self.rng, self.previous, self.cfg.pinned);
        let seed = self.rng.next_u64();
        for s in &mut self.surfaces {
            if let Some(v) = &mut s.view {
                v.scene.start(kind, seed);
            }
        }
        let now = Instant::now();
        self.phase = Phase::Animating { kind, seed, start: now, done: 0 };
        let inserted = self
            .handle
            .insert_source(Timer::from_deadline(now), |_, _, app: &mut App| app.tick());
        if inserted.is_err() {
            self.exit = true;
        }
    }

    /// Runs the simulation steps that are due and schedules the next.
    fn tick(&mut self) -> TimeoutAction {
        let Phase::Animating { kind, seed, start, done } = self.phase else {
            return TimeoutAction::Drop;
        };
        let total = kind.duration();
        let (n, start) = pacing::steps_due(Instant::now(), start, done, total);
        for _ in 0..n {
            for s in &mut self.surfaces {
                if let Some(v) = &mut s.view {
                    v.step();
                }
            }
        }
        let done = done + n;
        if done >= total {
            self.previous = Some(kind);
            self.phase = Phase::Resting;
            let rest = Duration::from_secs(u64::from(REST_STEPS / crate::effects::STEPS_PER_SECOND));
            let inserted = self.handle.insert_source(Timer::from_duration(rest), |_, _, app: &mut App| {
                app.start_effect();
                TimeoutAction::Drop
            });
            if inserted.is_err() {
                self.exit = true;
            }
            return TimeoutAction::Drop;
        }
        self.phase = Phase::Animating { kind, seed, start, done };
        TimeoutAction::ToInstant(pacing::deadline(start, done))
    }

    fn draw_all(&mut self) {
        for i in 0..self.surfaces.len() {
            self.draw(i);
        }
    }

    fn draw(&mut self, idx: usize) {
        let s = &mut self.surfaces[idx];
        let Some(v) = &mut s.view else { return };
        let free = [v.next, 1 - v.next]
            .into_iter()
            .find(|&b| !v.buffers[b].slot().has_active_buffers());
        let ready = pacing::should_draw(SurfaceState {
            configured: s.configured,
            changed: v.changed,
            callback_pending: s.frame_pending,
            buffer_free: free.is_some(),
        });
        let (true, Some(b)) = (ready, free) else { return };

        let Some(canvas) = v.buffers[b].canvas(&mut v.pool) else { return };
        let (pixels, _) = canvas.as_chunks_mut::<4>();
        let stride = v.width;
        if v.blank[b] {
            v.renderer.paint_all(pixels, stride, &v.place, v.scene.grid());
            v.blank[b] = false;
        } else {
            v.renderer.paint_set(pixels, stride, &v.place, v.scene.grid(), &v.stale[b]);
        }
        v.stale[b].clear();

        let surface = s.layer.wl_surface();
        if v.damage_all {
            surface.damage_buffer(0, 0, v.width as i32, v.height as i32);
        } else {
            render::damage_rects(&v.damage, &v.place, &mut self.rects);
            for r in &self.rects {
                surface.damage_buffer(r.x as i32, r.y as i32, r.w as i32, r.h as i32);
            }
        }
        v.damage.clear();
        v.damage_all = false;
        v.changed = false;

        if v.buffers[b].attach_to(surface).is_err() {
            return;
        }
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        s.frame_pending = true;
        s.layer.commit();
        v.next = 1 - b;
    }

    /// Closes on input, unless an idle lock is on its way: then the
    /// screensaver stays up until the lock covers the screen and stops it.
    fn dismiss(&mut self) {
        if !self.exit && !startup::lock_pending(&startup::runtime_dir(), startup::now_ms()) {
            self.exit = true;
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if let Some(i) = self.index_of(surface) {
            self.surfaces[i].int_scale = factor.max(1);
            self.rebuild(i);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, _: u32) {
        if let Some(i) = self.index_of(surface) {
            self.surfaces[i].frame_pending = false;
            self.first_shown.get_or_insert_with(Instant::now);
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.add_output(output);
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.surfaces.retain(|s| s.output != output);
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.surfaces.retain(|s| &s.layer != layer);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(i) = self.index_of(layer.wl_surface()) else { return };
        let s = &mut self.surfaces[i];
        let (w, h) = configure.new_size;
        s.logical = (w.max(1), h.max(1));
        s.configured = true;
        self.rebuild(i);
        if matches!(self.phase, Phase::Waiting) {
            self.start_effect();
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        let input = match cap {
            Capability::Keyboard => Input::Keyboard(seat.get_keyboard(qh, Keyboard)),
            Capability::Pointer => Input::Pointer(seat.get_pointer(qh, Pointer)),
            Capability::Touch => Input::Touch(seat.get_touch(qh, Touch)),
            _ => return,
        };
        self.inputs.push((seat, cap, input));
    }

    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        let mut i = 0;
        while i < self.inputs.len() {
            if self.inputs[i].0 == seat && self.inputs[i].1 == cap {
                self.inputs.swap_remove(i).2.release();
            } else {
                i += 1;
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.inputs.retain(|(s, _, _)| *s != seat);
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(App);
delegate_dispatch2!(App);

impl Dispatch2<wl_keyboard::WlKeyboard, App> for Keyboard {
    fn event(&self, app: &mut App, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &Connection, _: &QueueHandle<App>) {
        // Presses only: the release of a key held while we started (the
        // shortcut that launched us) must not dismiss.
        if let wl_keyboard::Event::Key { state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } = event {
            app.dismiss();
        }
    }
}

impl Dispatch2<wl_pointer::WlPointer, App> for Pointer {
    fn event(&self, app: &mut App, pointer: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &Connection, _: &QueueHandle<App>) {
        match event {
            // No cursor image over our surfaces, even where hyprctl is absent.
            wl_pointer::Event::Enter { serial, .. } => pointer.set_cursor(serial, None, 0, 0),
            wl_pointer::Event::Motion { .. } => {
                if pacing::motion_dismisses(Instant::now(), app.first_shown) {
                    app.dismiss();
                }
            }
            wl_pointer::Event::Button { state: WEnum::Value(wl_pointer::ButtonState::Pressed), .. }
            | wl_pointer::Event::Axis { .. }
            | wl_pointer::Event::AxisDiscrete { .. }
            | wl_pointer::Event::AxisValue120 { .. } => app.dismiss(),
            _ => {}
        }
    }
}

impl Dispatch2<wl_touch::WlTouch, App> for Touch {
    fn event(&self, app: &mut App, _: &wl_touch::WlTouch, event: wl_touch::Event, _: &Connection, _: &QueueHandle<App>) {
        if let wl_touch::Event::Down { .. } | wl_touch::Event::Motion { .. } = event {
            app.dismiss();
        }
    }
}

impl Dispatch2<WpFractionalScaleV1, App> for Fractional {
    fn event(&self, app: &mut App, _: &WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &Connection, _: &QueueHandle<App>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(i) = app.index_of(&self.0)
        {
            app.surfaces[i].frac_scale = Some(scale.max(1));
            app.rebuild(i);
        }
    }
}

// The remaining protocol objects send no events.
impl Dispatch2<WpFractionalScaleManagerV1, App> for Global {
    fn event(&self, _: &mut App, _: &WpFractionalScaleManagerV1, _: <WpFractionalScaleManagerV1 as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl Dispatch2<WpViewporter, App> for Global {
    fn event(&self, _: &mut App, _: &WpViewporter, _: <WpViewporter as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl Dispatch2<WpViewport, App> for Global {
    fn event(&self, _: &mut App, _: &WpViewport, _: <WpViewport as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}
