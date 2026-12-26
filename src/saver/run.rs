//! The screensaver: one overlay layer surface per monitor (on GNOME, which
//! has no layer shell, one fullscreen window per monitor). Ticked monitors
//! play the animation, the others are cleared to black once. Any real input
//! closes it.

use crate::dismiss::{Dismiss, IgnoredInput};
use crate::anim::Letters;
use crate::config::{self, Config};
use crate::daemon::watch::{EXIT_NO_GPU, INPUT_IGNORED, NORMAL_CLOSE};
use crate::render::atlas::{Atlas, BRAILLE_FONT};
use crate::render::Renderer;
use crate::show::{Show, Showing};
use crate::wl::{desktop_mode, monitor_id, Mode};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::EventLoop;
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers};
use smithay_client_toolkit::seat::pointer::{PointerData, PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowDecorations, WindowHandler};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface};
use wayland_client::{Connection, Proxy, QueueHandle};

const FONT: &[u8] = include_bytes!("../../assets/DejaVuSansMono.ttf");
/// With lock on, keep the saver up this long so the lock screen covers it.
const LOCK_LINGER: Duration = Duration::from_secs(1);

/// GPU objects shared by all monitors, made on the first configure.
struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// The shell that places the saver surfaces.
enum Shell {
    Layer(LayerShell),
    /// GNOME: fullscreen xdg_toplevel windows.
    Xdg(XdgShell),
}

/// A monitor's saver surface: a layer surface, or a fullscreen window on GNOME.
/// Dropping either destroys its wl_surface.
enum Kind {
    Layer(LayerSurface),
    Window(Window),
}

impl Kind {
    fn wl_surface(&self) -> &wl_surface::WlSurface {
        match self {
            Kind::Layer(l) => l.wl_surface(),
            Kind::Window(w) => w.wl_surface(),
        }
    }
}

/// Field order matters: fields drop top to bottom, and the GPU surface in
/// `target` must be gone before the Wayland surface in `kind` is destroyed.
struct Screen {
    /// Set once configured.
    target: Option<Target>,
    kind: Kind,
    output: wl_output::WlOutput,
    id: String,
    animate: bool,
    /// Never reused, unlike the index (screens come and go), so it can key `Saver::showing`.
    serial: usize,
}

struct Target {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    show: Option<Show>,
    /// Black screens are drawn once; animated ones after `saver_minutes` too.
    drawn_black: bool,
}

fn build_atlas(cfg: &Config) -> Atlas {
    Atlas::build(FONT, BRAILLE_FONT, cfg.cell_width, cfg.cell_height)
}

struct Saver {
    cfg: Config,
    /// The letters' shapes, drawn on a thread of their own while the graphics
    /// card starts.
    atlas: Arc<OnceLock<Atlas>>,
    from_daemon: bool,
    conn: Connection,
    registry: RegistryState,
    outputs: OutputState,
    seat: SeatState,
    compositor: CompositorState,
    shell: Shell,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    /// The pointer enter we last hid the mouse pointer for.
    hidden_enter: Option<u32>,
    screens: Vec<Screen>,
    /// What each screen shows, so monitors avoid the same item.
    showing: Showing,
    next_serial: usize,
    gpu: Option<Gpu>,
    dismiss: Dismiss,
    ignored: IgnoredInput,
    /// Set when input closed the saver; exit happens at this time.
    exit_at: Option<Instant>,
    start: Instant,
    last_frame: Instant,
    letters: Letters,
    first_frame_logged: bool,
    /// Set when the saver cannot go on (no GPU); the loop exits with this code.
    fatal: Option<i32>,
}

/// Run the screensaver; returns the process exit code.
pub fn run(cfg: Config, from_daemon: bool) -> i32 {
    // SIGTERM (uninstall, the daemon stopping it) closes like input does.
    // Registered first: the daemon may stop the saver while it is still
    // setting up, and dying of the signal would count as a crash.
    let term = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&term));
    let cache = config::cache_dir();
    let _ = std::fs::create_dir_all(&cache);
    crate::cachedir::tidy_logged(&cache);
    let lock = match std::fs::File::create(cache.join("saver.lock")) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("saver: cannot create lock file: {e}");
            return 1;
        }
    };
    if lock.try_lock().is_err() {
        eprintln!("saver: already running");
        return NORMAL_CLOSE;
    }
    let _ = std::fs::write(cache.join("saver.pid"), std::process::id().to_string());

    let atlas = Arc::new(OnceLock::new());
    std::thread::spawn({
        let (atlas, cfg) = (Arc::clone(&atlas), cfg.clone());
        move || _ = atlas.get_or_init(|| build_atlas(&cfg))
    });

    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("saver: no Wayland display: {e}");
            return 1;
        }
    };
    let (globals, queue) = match registry_queue_init::<Saver>(&conn) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("saver: {e}");
            return 1;
        }
    };
    let qh = queue.handle();
    let compositor = match CompositorState::bind(&globals, &qh) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("saver: no wl_compositor: {e}");
            return 1;
        }
    };
    let mode = match desktop_mode() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("saver: {e}");
            return 1;
        }
    };
    let shell = match mode {
        Mode::LayerShell => match LayerShell::bind(&globals, &qh) {
            Ok(l) => Shell::Layer(l),
            Err(e) => {
                eprintln!("saver: the compositor has no layer shell: {e}");
                return 1;
            }
        },
        Mode::Gnome => match XdgShell::bind(&globals, &qh) {
            Ok(x) => Shell::Xdg(x),
            Err(e) => {
                eprintln!("saver: the compositor has no xdg shell: {e}");
                return 1;
            }
        },
    };
    let now = Instant::now();
    let mut saver = Saver {
        cfg,
        from_daemon,
        conn: conn.clone(),
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        seat: SeatState::new(&globals, &qh),
        compositor,
        shell,
        keyboard: None,
        pointer: None,
        hidden_enter: None,
        screens: Vec::new(),
        atlas,
        showing: Showing::default(),
        next_serial: 0,
        gpu: None,
        dismiss: Dismiss::new(now),
        ignored: IgnoredInput::default(),
        exit_at: None,
        start: now,
        last_frame: now,
        letters: Letters::default(),
        first_frame_logged: false,
        fatal: None,
    };

    let mut event_loop: EventLoop<Saver> = match EventLoop::try_new() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("saver: event loop: {e}");
            return 1;
        }
    };
    if let Err(e) = WaylandSource::new(conn, queue).insert(event_loop.handle()) {
        eprintln!("saver: event source: {e}");
        return 1;
    }

    let period = Duration::from_secs_f64(1.0 / saver.cfg.fps_cap.max(1) as f64);
    let mut next_frame = Instant::now();
    let code = loop {
        let now = Instant::now();
        if term.load(std::sync::atomic::Ordering::Relaxed) {
            saver.exit_at.get_or_insert(now);
        }
        if let Some(code) = saver.fatal {
            break code;
        }
        if saver.exit_at.is_some_and(|t| now >= t) {
            break NORMAL_CLOSE;
        }
        if now >= next_frame {
            saver.draw(now);
            next_frame += period;
            if next_frame < now {
                next_frame = now + period;
            }
        }
        let wait = next_frame.saturating_duration_since(Instant::now());
        if let Err(e) = event_loop.dispatch(Some(wait), &mut saver) {
            eprintln!("saver: Wayland error: {e}");
            break 1;
        }
        saver.hide_pointer();
        saver.report_ignored();
    };
    // Wayland objects (and the GPU surfaces on them) must go before the event
    // queue inside `event_loop`, which would otherwise drop first.
    drop(saver);
    drop(event_loop);
    let _ = std::fs::remove_file(config::cache_dir().join("saver.pid"));
    code
}

impl Saver {
    /// Hide the mouse pointer once per enter. Not done in `pointer_frame`:
    /// when the saver opens under a still mouse, COSMIC sends the enter without
    /// the frame event that `pointer_frame` waits for.
    fn hide_pointer(&mut self) {
        let Some(p) = &self.pointer else { return };
        let enter = p.data::<PointerData<()>>().and_then(|d| d.latest_enter_serial());
        if let Some(serial) = enter.filter(|_| enter != self.hidden_enter) {
            p.set_cursor(serial, None, 0, 0);
            self.hidden_enter = enter;
        }
    }

    /// Tell the watcher, which reads our stdout, that input was ignored on
    /// purpose. Not while closing: a saver stuck there must still be killed.
    fn report_ignored(&mut self) {
        if self.from_daemon && self.exit_at.is_none() && self.ignored.due(Instant::now()) {
            use std::io::Write;
            // The watcher may be gone; the saver then goes on alone.
            let _ = writeln!(std::io::stdout(), "{INPUT_IGNORED}");
        }
    }

    fn add_screen(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let Some(info) = self.outputs.info(&output) else { return };
        let id = monitor_id(&info);
        let animate = self.cfg.animates(&id);
        if !animate && !self.cfg.blank_other_outputs {
            eprintln!("saver: leaving {id} alone");
            return;
        }
        let surface = self.compositor.create_surface(qh);
        let kind = match &self.shell {
            Shell::Layer(shell) => {
                let layer = shell.create_layer_surface(qh, surface, Layer::Overlay, Some("asciiglow"), Some(&output));
                layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
                layer.set_exclusive_zone(-1);
                layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
                layer.set_size(0, 0);
                layer.wl_surface().set_buffer_scale(info.scale_factor.max(1));
                layer.commit();
                Kind::Layer(layer)
            }
            Shell::Xdg(shell) => {
                let window = shell.create_window(surface, WindowDecorations::None, qh);
                window.set_title("ASCII Glow");
                window.set_app_id("asciiglow");
                window.set_fullscreen(Some(&output));
                window.wl_surface().set_buffer_scale(info.scale_factor.max(1));
                window.commit();
                Kind::Window(window)
            }
        };
        eprintln!("saver: {} {id}", if animate { "animated" } else { "black" });
        let serial = self.next_serial;
        self.next_serial += 1;
        self.screens.push(Screen { target: None, kind, output, id, animate, serial });
    }

    fn screen_index(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.screens.iter().position(|s| s.kind.wl_surface() == surface)
    }

    /// (Re)build a screen's GPU target for a configured size in logical pixels.
    fn configure_screen(&mut self, idx: usize, w: u32, h: u32) {
        if self.fatal.is_some() {
            return;
        }
        let scale = self.outputs.info(&self.screens[idx].output).map(|i| i.scale_factor.max(1)).unwrap_or(1) as u32;
        let (pw, ph) = (w.max(1) * scale, h.max(1) * scale);
        if let Some(t) = self.screens[idx].target.as_mut() {
            if (t.config.width, t.config.height) == (pw, ph) {
                return;
            }
        }
        // The instance must outlive the surface, so surfaces come from the shared instance.
        if self.gpu.is_none() {
            let instance = wgpu::Instance::default();
            let Some(surface) = self.make_surface(&instance, idx) else { return };
            let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            }));
            let adapter = match adapter {
                Ok(a) => a,
                Err(e) => return self.no_gpu(&instance, &format!("no GPU adapter ({e})")),
            };
            let device = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()));
            let (device, queue) = match device {
                Ok(d) => d,
                Err(e) => return self.no_gpu(&instance, &format!("no GPU device ({e})")),
            };
            self.gpu = Some(Gpu { instance, adapter, device, queue });
            self.build_target(idx, surface, pw, ph);
        } else {
            let instance = self.gpu.as_ref().map(|g| g.instance.clone()).unwrap();
            // A wl_surface may carry only one GPU surface: drop the old one
            // (size change) before making the new one.
            self.screens[idx].target = None;
            let Some(surface) = self.make_surface(&instance, idx) else { return };
            self.build_target(idx, surface, pw, ph);
        }
    }

    /// Without a GPU nothing can be drawn: log what wgpu sees and exit with
    /// `EXIT_NO_GPU` instead of staying up invisible.
    fn no_gpu(&mut self, instance: &wgpu::Instance, what: &str) {
        let seen: Vec<String> = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()))
            .iter()
            .map(|a| {
                let i = a.get_info();
                format!("{} ({:?})", i.name, i.backend)
            })
            .collect();
        let seen = if seen.is_empty() { "none".to_string() } else { seen.join(", ") };
        eprintln!("saver: {what}; adapters wgpu can see: {seen}");
        self.fatal = Some(EXIT_NO_GPU);
    }

    fn make_surface(&self, instance: &wgpu::Instance, idx: usize) -> Option<wgpu::Surface<'static>> {
        let display = NonNull::new(self.conn.backend().display_ptr() as *mut _)?;
        let wl = NonNull::new(self.screens[idx].kind.wl_surface().id().as_ptr() as *mut _)?;
        // Safety: the display and the wl_surface outlive the wgpu surface:
        // `Screen` declares `target` before `kind` (which owns the wl_surface
        // for both layer surfaces and windows), so it drops first, and
        // `run` drops `saver` (all screens) before `event_loop`, whose
        // WaylandSource holds the last Connection.
        unsafe {
            instance
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: Some(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display))),
                    raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(wl)),
                })
                .map_err(|e| eprintln!("saver: surface: {e}"))
                .ok()
        }
    }

    fn build_target(&mut self, idx: usize, surface: wgpu::Surface<'static>, w: u32, h: u32) {
        let Some(gpu) = self.gpu.as_ref() else { return };
        let Some(mut config) = surface.get_default_config(&gpu.adapter, w, h) else {
            eprintln!("saver: surface not supported");
            return;
        };
        let caps = surface.get_capabilities(&gpu.adapter);
        if let Some(f) = caps.formats.iter().find(|f| f.is_srgb()) {
            config.format = *f;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&gpu.device, &config);
        let cfg = &self.cfg;
        let atlas = self.atlas.get_or_init(|| build_atlas(cfg));
        let renderer = Renderer::new(&gpu.device, &gpu.queue, config.format, w, h, atlas, cfg.bloom_strength);
        let serial = self.screens[idx].serial;
        let show = self.screens[idx].animate.then(|| Show::new(cfg, w, h, false, self.showing.clone(), serial));
        self.screens[idx].target = Some(Target { surface, config, renderer, show, drawn_black: false });
    }

    fn draw(&mut self, now: Instant) {
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        let t = (now - self.start).as_secs_f32();
        let blank = t >= self.cfg.saver_minutes * 60.0;
        let Some(gpu) = self.gpu.as_ref() else { return };
        let mut drew = false;
        for screen in &mut self.screens {
            let Some(target) = screen.target.as_mut() else { continue };
            let animated = target.show.is_some() && !blank;
            if !animated && target.drawn_black {
                continue;
            }
            self.letters.clear();
            let mut offset = [0.0, 0.0];
            if animated {
                if let Some(show) = target.show.as_mut() {
                    offset = show.frame(&self.cfg, dt, t, &mut self.letters);
                }
            } else {
                target.drawn_black = true;
            }
            let frame = match target.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                _ => {
                    target.surface.configure(&gpu.device, &target.config);
                    target.drawn_black = false;
                    continue;
                }
            };
            let view = frame.texture.create_view(&Default::default());
            target.renderer.render(&gpu.device, &gpu.queue, &view, &self.letters, offset);
            gpu.queue.present(frame);
            drew = true;
        }
        if drew && !self.first_frame_logged {
            self.first_frame_logged = true;
            eprintln!("saver: first frame after {} ms", self.start.elapsed().as_millis());
        }
    }

    /// Real input: `closes` decides whether it ends the saver.
    fn input(&mut self, now: Instant, closes: impl FnOnce(&mut Dismiss, Instant) -> bool) {
        if closes(&mut self.dismiss, now) {
            self.close();
        } else {
            self.ignored.saw(now);
        }
    }

    /// Input closed the saver.
    fn close(&mut self) {
        if self.exit_at.is_some() {
            return;
        }
        if self.from_daemon && self.cfg.lock_on_close {
            match std::process::Command::new("loginctl").arg("lock-session").status() {
                Ok(s) if s.success() => {}
                Ok(s) => eprintln!("saver: loginctl lock-session failed: {s}"),
                Err(e) => eprintln!("saver: loginctl lock-session failed: {e}"),
            }
            self.exit_at = Some(Instant::now() + LOCK_LINGER);
        } else {
            self.exit_at = Some(Instant::now());
        }
    }

    fn remove_output(&mut self, output: &wl_output::WlOutput) {
        for s in self.screens.iter().filter(|s| &s.output == output) {
            eprintln!("saver: monitor removed: {}", s.id);
        }
        self.screens.retain(|s| &s.output != output);
    }
}

impl CompositorHandler for Saver {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Saver {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.add_screen(qh, output);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.remove_output(&output);
    }
}

impl LayerShellHandler for Saver {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.screens.retain(|s| !matches!(&s.kind, Kind::Layer(l) if l == layer));
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(idx) = self.screen_index(layer.wl_surface()) else { return };
        self.configure_screen(idx, configure.new_size.0, configure.new_size.1);
    }
}

/// A fullscreen window's size: the configured one, else the output's logical size, else 1x1.
pub fn window_size(configured: (Option<NonZeroU32>, Option<NonZeroU32>), logical: Option<(i32, i32)>) -> (u32, u32) {
    if let (Some(w), Some(h)) = configured {
        return (w.get(), h.get());
    }
    match logical {
        Some((w, h)) if w > 0 && h > 0 => (w as u32, h as u32),
        _ => (1, 1),
    }
}

impl WindowHandler for Saver {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.close();
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window, configure: WindowConfigure, _: u32) {
        let Some(idx) = self.screen_index(window.wl_surface()) else { return };
        let logical = self.outputs.info(&self.screens[idx].output).and_then(|i| i.logical_size);
        let (w, h) = window_size(configure.new_size, logical);
        self.configure_screen(idx, w, h);
    }
}

impl SeatHandler for Saver {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat.get_keyboard(qh, &seat, None).ok();
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
        if cap == Capability::Pointer {
            if let Some(p) = self.pointer.take() {
                p.release();
            }
            self.hidden_enter = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for Saver {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {
        self.input(Instant::now(), |d, now| d.press(now));
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
    }
}

impl PointerHandler for Saver {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        let now = Instant::now();
        for ev in events {
            match ev.kind {
                PointerEventKind::Motion { .. } => self.input(now, |d, now| d.pointer(now, ev.position.0, ev.position.1)),
                PointerEventKind::Press { .. } | PointerEventKind::Axis { .. } => self.input(now, |d, now| d.press(now)),
                // Sent when the saver opens under the pointer: not input.
                PointerEventKind::Enter { .. } => {
                    self.dismiss.pointer(now, ev.position.0, ev.position.1);
                }
                _ => {}
            }
        }
    }
}

impl ProvidesRegistryState for Saver {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(Saver);
delegate_dispatch2!(Saver);

#[cfg(test)]
mod tests {
    use super::window_size;
    use std::num::NonZeroU32;

    #[test]
    fn window_size_prefers_configure_then_output() {
        let n = |v| NonZeroU32::new(v);
        assert_eq!(window_size((n(1920), n(1080)), Some((2560, 1440))), (1920, 1080));
        assert_eq!(window_size((None, None), Some((2560, 1440))), (2560, 1440));
        assert_eq!(window_size((None, None), None), (1, 1));
    }
}
