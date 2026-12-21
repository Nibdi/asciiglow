//! The Windows screensaver (`/s`): one borderless fullscreen window per
//! monitor. Ticked monitors animate, the rest are drawn black once, the
//! pointer is hidden, and input closes it (same rules as on Linux).

use super::monitors::{friendly_names, monitor_id};
use super::plan::{clamp_size, role, screen_point, surface_fits, RecentEvents, Role};
use crate::anim::Instance;
use crate::config::{self, Config};
use crate::debounce::Debounce;
use crate::dismiss::Dismiss;
use crate::render::atlas::{Atlas, BRAILLE_FONT};
use crate::render::Renderer;
use crate::show::{Show, Showing};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Fullscreen, Window, WindowId, WindowLevel};

const FONT: &[u8] = include_bytes!("../../assets/DejaVuSansMono.ttf");

struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

struct Screen {
    // Field order matters for drop: the surface goes before its window.
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    /// Playback for ticked monitors; None draws black.
    show: Option<Show>,
    drawn_black: bool,
    /// Playback is rebuilt only once the size has settled (Windows resizes a
    /// new fullscreen window several times).
    resize_wait: Debounce,
    /// The surface is configured for the window's current size.
    ready: bool,
    /// The window was made visible (after its first frame).
    shown: bool,
    window: Arc<Window>,
    id: String,
    /// Never reused, so it can key `Saver::showing`.
    serial: usize,
}

struct Saver {
    // Screens (surfaces) drop before the GPU device.
    screens: Vec<Screen>,
    /// What each screen shows, so monitors avoid the same item.
    showing: Showing,
    next_serial: usize,
    gpu: Option<Gpu>,
    cfg: Config,
    dismiss: Dismiss,
    start: Instant,
    last_frame: Instant,
    next_frame: Instant,
    instances: Vec<Instance>,
    first_frame_logged: bool,
    started: bool,
    /// Last time one of our windows moved, resized or changed focus.
    unsettled_at: Instant,
    /// Recent input, logged when a key closes the saver.
    recent: RecentEvents,
    /// Raw input device names, looked up once per device.
    device_names: std::collections::HashMap<winit::event::DeviceId, String>,
}

/// Input this soon after a window moved, resized or changed focus is ignored:
/// Windows (and Wine) can send a key event such as Alt as a fullscreen window
/// takes focus, and pointer positions jump while windows move into place.
const QUIET_AFTER_CHANGE: Duration = Duration::from_secs(1);

/// Run until input closes it. Returns the exit code.
pub fn run(cfg: Config) -> i32 {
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
        return 0;
    }
    let event_loop = match EventLoop::new() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("saver: no event loop: {e}");
            return 1;
        }
    };
    let now = Instant::now();
    let mut saver = Saver {
        screens: Vec::new(),
        showing: Showing::default(),
        next_serial: 0,
        gpu: None,
        cfg,
        dismiss: Dismiss::new(now),
        start: now,
        last_frame: now,
        next_frame: now,
        instances: Vec::new(),
        first_frame_logged: false,
        started: false,
        unsettled_at: now,
        recent: RecentEvents::new(12),
        device_names: std::collections::HashMap::new(),
    };
    if let Err(e) = event_loop.run_app(&mut saver) {
        eprintln!("saver: event loop error: {e}");
        return 1;
    }
    // Surfaces before the device and windows.
    let closing = Instant::now();
    drop(saver);
    eprintln!("saver: graphics shut down in {} ms", closing.elapsed().as_millis());
    drop(lock);
    0
}

impl Saver {
    fn frame_period(&self) -> Duration {
        Duration::from_secs_f64(1.0 / self.cfg.fps_cap.max(1) as f64)
    }

    fn open_screens(&mut self, el: &ActiveEventLoop) {
        let friendly = friendly_names();
        for monitor in el.available_monitors() {
            let gdi = monitor.name().unwrap_or_default();
            let id = monitor_id(&gdi, &friendly);
            let r = role(&self.cfg, &id);
            if r == Role::Skip {
                eprintln!("saver: left alone {id}");
                continue;
            }
            // Place the window on its monitor first; fullscreen alone may
            // leave it on the main monitor (seen under Wine). No size: Windows
            // rescales a set size when the window lands on a monitor with
            // another scale (a 300% TV made it 3x too big). Hidden until its
            // first frame, so no white window flashes up.
            // Not on top yet: without a graphics driver Windows refuses to draw
            // in a window that is both fullscreen and on top (see draw).
            let attrs = Window::default_attributes()
                .with_position(monitor.position())
                .with_visible(false)
                .with_title("ASCII Glow")
                .with_decorations(false)
                .with_fullscreen(Some(Fullscreen::Borderless(Some(monitor.clone()))));
            let window = match el.create_window(attrs) {
                Ok(w) => Arc::new(w),
                Err(e) => {
                    eprintln!("saver: cannot open a window on {id}: {e}");
                    continue;
                }
            };
            window.set_cursor_visible(false);
            if let Err(e) = self.add_screen(window, id.clone(), r == Role::Animate) {
                eprintln!("saver: {id}: {e}");
                continue;
            }
            eprintln!("saver: {} {id}", if r == Role::Animate { "animated" } else { "black" });
        }
    }

    fn add_screen(&mut self, window: Arc<Window>, id: String, animate: bool) -> Result<(), String> {
        if self.gpu.is_none() {
            let instance = wgpu::Instance::default();
            let probe = instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
            let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&probe),
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            }))
            .map_err(|e| format!("no GPU adapter: {e}"))?;
            let (device, queue) =
                pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).map_err(|e| e.to_string())?;
            drop(probe);
            // Log GPU errors instead of crashing; the next resize or frame
            // usually fixes them.
            device.on_uncaptured_error(std::sync::Arc::new(|e: wgpu::Error| eprintln!("saver: GPU error: {e}")));
            self.gpu = Some(Gpu { instance, adapter, device, queue });
        }
        let gpu = self.gpu.as_ref().expect("gpu set above");
        let surface = gpu.instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        let size = window.inner_size();
        let max = gpu.device.limits().max_texture_dimension_2d;
        let ready = surface_fits(size.width, size.height, max);
        let (w, h) = clamp_size(size.width, size.height, max);
        let mut config = surface.get_default_config(&gpu.adapter, w, h).ok_or("surface not supported")?;
        let caps = surface.get_capabilities(&gpu.adapter);
        if let Some(f) = caps.formats.iter().find(|f| f.is_srgb()) {
            config.format = *f;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        if ready {
            surface.configure(&gpu.device, &config);
        }
        let atlas = Atlas::build(FONT, BRAILLE_FONT, self.cfg.cell_width, self.cfg.cell_height);
        let renderer = Renderer::new(&gpu.device, &gpu.queue, config.format, w, h, &atlas, self.cfg.bloom_strength);
        let serial = self.next_serial;
        self.next_serial += 1;
        let show = animate.then(|| Show::new(&self.cfg, w, h, false, self.showing.clone(), serial));
        let resize_wait = Debounce::new(Duration::from_millis(300));
        self.screens.push(Screen { surface, config, renderer, show, drawn_black: false, resize_wait, window, id, ready, shown: false, serial });
        Ok(())
    }

    fn resize(&mut self, idx: usize, w: u32, h: u32) {
        let Some(gpu) = self.gpu.as_ref() else { return };
        let screen = &mut self.screens[idx];
        let max = gpu.device.limits().max_texture_dimension_2d;
        if !surface_fits(w, h, max) {
            // Passing size while the window settles; wait for the next one.
            eprintln!("saver: {} reported {w}x{h}, too big for the GPU, waiting", screen.id);
            screen.ready = false;
            return;
        }
        if screen.ready && screen.config.width == w && screen.config.height == h {
            return;
        }
        screen.ready = true;
        screen.config.width = w;
        screen.config.height = h;
        screen.surface.configure(&gpu.device, &screen.config);
        screen.renderer.resize(&gpu.device, w, h);
        screen.resize_wait.push(Instant::now(), (w, h));
        screen.drawn_black = false;
    }

    fn draw(&mut self, now: Instant) {
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        let t = (now - self.start).as_secs_f32();
        let blank = t >= self.cfg.saver_minutes * 60.0;
        let Some(gpu) = self.gpu.as_ref() else { return };
        let mut drew = false;
        for screen in &mut self.screens {
            if let Some((w, h)) = screen.resize_wait.poll(now) {
                let at = screen.window.outer_position().map(|p| format!("{},{}", p.x, p.y)).unwrap_or_else(|_| "?".into());
                eprintln!("saver: {} is {w}x{h} at {at}", screen.id);
                if screen.show.is_some() {
                    screen.show = Some(Show::new(&self.cfg, w, h, false, self.showing.clone(), screen.serial));
                }
            }
            if !screen.ready {
                continue;
            }
            let animated = screen.show.is_some() && !blank;
            if !animated && screen.drawn_black {
                continue;
            }
            self.instances.clear();
            let mut offset = [0.0, 0.0];
            if animated {
                if let Some(show) = screen.show.as_mut() {
                    offset = show.frame(&self.cfg, dt, t, &mut self.instances);
                }
            } else {
                screen.drawn_black = true;
            }
            let frame = match screen.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                _ => {
                    screen.surface.configure(&gpu.device, &screen.config);
                    screen.drawn_black = false;
                    continue;
                }
            };
            let view = frame.texture.create_view(&Default::default());
            screen.renderer.render(&gpu.device, &gpu.queue, &view, &self.instances, offset);
            screen.window.pre_present_notify();
            gpu.queue.present(frame);
            if !screen.shown {
                screen.shown = true;
                screen.window.set_visible(true);
                screen.window.set_window_level(WindowLevel::AlwaysOnTop);
                // Keys go to the focused window; a hidden one never got focus.
                screen.window.focus_window();
            }
            drew = true;
        }
        if drew && !self.first_frame_logged {
            self.first_frame_logged = true;
            eprintln!("saver: first frame after {} ms", self.start.elapsed().as_millis());
        }
    }
}

impl ApplicationHandler for Saver {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.started {
            return;
        }
        self.started = true;
        self.open_screens(el);
        if self.screens.is_empty() {
            eprintln!("saver: no monitor to draw on");
            el.exit();
        }
        self.next_frame = Instant::now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let now = Instant::now();
        let Some(idx) = self.screens.iter().position(|s| s.window.id() == id) else { return };
        let ms = self.start.elapsed().as_millis();
        match &event {
            WindowEvent::KeyboardInput { event: k, is_synthetic, .. } => self.recent.push(
                ms,
                format!(
                    "key {:?} {:?} physical {:?}{}{} on {}",
                    k.state,
                    k.logical_key,
                    k.physical_key,
                    if k.repeat { " repeat" } else { "" },
                    if *is_synthetic { " synthetic" } else { "" },
                    self.screens[idx].id
                ),
            ),
            WindowEvent::Focused(f) => self.recent.push(ms, format!("focus {f} on {}", self.screens[idx].id)),
            WindowEvent::Moved(p) => self.recent.push(ms, format!("moved to {},{} ({})", p.x, p.y, self.screens[idx].id)),
            WindowEvent::Resized(sz) => self.recent.push(ms, format!("resized to {}x{} ({})", sz.width, sz.height, self.screens[idx].id)),
            WindowEvent::MouseInput { state, button, .. } => self.recent.push(ms, format!("mouse {button:?} {state:?}")),
            _ => {}
        }
        let close: Option<String> = match event {
            WindowEvent::CloseRequested => Some("a close request".into()),
            // Synthetic key events are sent for keys held when a window gets
            // focus; they are not the user pressing anything.
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                let pressed = !is_synthetic && event.state == ElementState::Pressed;
                if pressed && now.duration_since(self.unsettled_at) < QUIET_AFTER_CHANGE {
                    eprintln!("saver: ignored a key while windows settle ({:?})", event.logical_key);
                    None
                } else {
                    (pressed && self.dismiss.press(now))
                        .then(|| format!("a key ({:?}, physical {:?})", event.logical_key, event.physical_key))
                }
            }
            WindowEvent::Focused(_) | WindowEvent::Moved(_) => {
                self.unsettled_at = now;
                self.dismiss.forget_anchor();
                None
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, .. } => self.dismiss.press(now).then(|| "a click".into()),
            // Windows sends no mouse events for touch once winit has asked for touch events.
            WindowEvent::Touch(t) if t.phase == TouchPhase::Started => self.dismiss.press(now).then(|| "a touch".into()),
            WindowEvent::MouseWheel { .. } => self.dismiss.press(now).then(|| "scrolling".into()),
            WindowEvent::CursorMoved { .. } if now.duration_since(self.unsettled_at) < QUIET_AFTER_CHANGE => {
                self.dismiss.forget_anchor();
                None
            }
            WindowEvent::CursorMoved { position, .. } => {
                let origin = self.screens[idx].window.inner_position().map(|p| (p.x, p.y)).unwrap_or((0, 0));
                let (x, y) = screen_point(origin, (position.x, position.y));
                self.dismiss.pointer(now, x, y).then(|| format!("the mouse moving to {x:.0},{y:.0}"))
            }
            WindowEvent::Resized(size) => {
                self.unsettled_at = now;
                self.dismiss.forget_anchor();
                self.resize(idx, size.width, size.height);
                None
            }
            _ => None,
        };
        if let Some(why) = close {
            eprintln!("saver: closed by {why} after {:.1} s", self.start.elapsed().as_secs_f32());
            if why.starts_with("a key") {
                eprintln!("saver: events before closing (device \"none\" = sent by software, not a keyboard):");
                for line in self.recent.lines() {
                    eprintln!("saver:   {line}");
                }
            }
            // Hidden before the graphics shut down: that takes a moment, in which
            // the picture would freeze and an old frame could show again.
            for s in &self.screens {
                s.window.set_visible(false);
            }
            el.exit();
        }
    }

    /// Raw key events carry the device they came from; software-made keys
    /// have none. Only recorded, for the close log.
    fn device_event(&mut self, _el: &ActiveEventLoop, device: winit::event::DeviceId, event: winit::event::DeviceEvent) {
        let winit::event::DeviceEvent::Key(k) = event else { return };
        use winit::platform::windows::DeviceIdExtWindows;
        let name = self
            .device_names
            .entry(device)
            .or_insert_with(|| device.persistent_identifier().unwrap_or_else(|| "none".into()))
            .clone();
        self.recent.push(self.start.elapsed().as_millis(), format!("raw key {:?} {:?} from device {name}", k.physical_key, k.state));
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if el.exiting() {
            return;
        }
        let now = Instant::now();
        if now >= self.next_frame {
            self.draw(now);
            self.next_frame += self.frame_period();
            if self.next_frame < now {
                self.next_frame = now + self.frame_period();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}
