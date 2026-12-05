//! Phase 1 host: a winit window driving the director and renderer.

use crate::anim::Instance;
use crate::config::Config;
use crate::debounce::Debounce;
use crate::grid::GridParams;
use crate::render::atlas::{Atlas, BRAILLE_FONT};
use crate::render::Renderer;
use crate::show::{Show, Showing};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

const FONT: &[u8] = include_bytes!("../assets/DejaVuSansMono.ttf");
/// How often the folder is re-checked while nothing is playable.

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
}

struct App {
    cfg: Config,
    gfx: Option<Gfx>,
    show: Option<Show>,
    start: Instant,
    last_frame: Instant,
    next_frame: Instant,
    instances: Vec<Instance>,
    first_frame_logged: bool,
    /// Grid rebuilds wait until the window size has settled.
    resize_wait: Debounce,
}

pub fn run(cfg: Config) {
    let event_loop = EventLoop::new().expect("event loop");
    let now = Instant::now();
    let mut app = App {
        cfg,
        gfx: None,
        show: None,
        start: now,
        last_frame: now,
        next_frame: now,
        instances: Vec::new(),
        first_frame_logged: false,
        resize_wait: Debounce::new(Duration::from_millis(500)),
    };
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("event loop error: {e}");
    }
}

impl App {
    fn frame_period(&self) -> Duration {
        Duration::from_secs_f64(1.0 / self.cfg.fps_cap as f64)
    }

    fn init_gfx(&mut self, el: &ActiveEventLoop) -> Gfx {
        let attrs = Window::default_attributes()
            .with_title("ASCII Glow")
            .with_inner_size(winit::dpi::LogicalSize::new(1600.0, 900.0));
        let window = Arc::new(el.create_window(attrs).expect("create window"));
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window.clone()).expect("create surface");
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .expect("no GPU adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("request device");
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("surface not supported by adapter");
        let caps = surface.get_capabilities(&adapter);
        if let Some(f) = caps.formats.iter().find(|f| f.is_srgb()) {
            config.format = *f;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&device, &config);
        let atlas = Atlas::build(FONT, BRAILLE_FONT, self.cfg.cell_width, self.cfg.cell_height);
        let renderer = Renderer::new(
            &device,
            &queue,
            config.format,
            config.width,
            config.height,
            &atlas,
            self.cfg.bloom_strength,
        );
        Gfx { window, surface, device, queue, config, renderer }
    }

    /// (Re)build the size-dependent state: grid, director, converter.
    fn build_stage(&mut self, w: u32, h: u32) {
        self.show = Some(Show::new(&self.cfg, w, h, true, Showing::default(), 0));
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        if let Some((w, h)) = self.resize_wait.poll(now) {
            let same = self.show.as_ref().is_some_and(|s| GridParams::from_config(&self.cfg, w, h) == *s.params());
            if !same {
                self.build_stage(w, h);
            }
        }
        let Some(show) = self.show.as_mut() else { return };
        self.instances.clear();
        let t = (now - self.start).as_secs_f32();
        let offset = show.frame(&self.cfg, dt, t, &mut self.instances);
        let Some(gfx) = self.gfx.as_mut() else { return };
        let frame = match gfx.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => {
                gfx.surface.configure(&gfx.device, &gfx.config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        gfx.renderer.render(&gfx.device, &gfx.queue, &view, &self.instances, offset);
        gfx.window.pre_present_notify();
        gfx.queue.present(frame);
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            eprintln!("first frame after {} ms", self.start.elapsed().as_millis());
        }
    }

    fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.config.width = w;
            gfx.config.height = h;
            gfx.surface.configure(&gfx.device, &gfx.config);
            gfx.renderer.resize(&gfx.device, w, h);
        }
        self.resize_wait.push(Instant::now(), (w, h));
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let gfx = self.init_gfx(el);
        let (w, h) = (gfx.config.width, gfx.config.height);
        self.gfx = Some(gfx);
        self.build_stage(w, h);
        self.next_frame = Instant::now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => self.resize(size.width, size.height),
            WindowEvent::KeyboardInput { event: KeyEvent { logical_key, state: ElementState::Pressed, .. }, .. } => {
                match logical_key.as_ref() {
                    Key::Named(NamedKey::Escape) | Key::Character("q") | Key::Character("Q") => el.exit(),
                    Key::Named(NamedKey::F11) | Key::Character("f") | Key::Character("F") => {
                        if let Some(gfx) = &self.gfx {
                            let fs = if gfx.window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) };
                            gfx.window.set_fullscreen(fs);
                        }
                    }
                    Key::Named(NamedKey::Space) => {
                        if let Some(show) = self.show.as_mut() {
                            show.skip();
                        }
                    }
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested => self.frame(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_frame {
            if let Some(gfx) = &self.gfx {
                gfx.window.request_redraw();
            }
            self.next_frame += self.frame_period();
            if self.next_frame < now {
                self.next_frame = now + self.frame_period();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}
