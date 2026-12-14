//! Settings window host: winit window, wgpu device, egui, and the live preview.

use super::model::{classify, Change};
use super::preparer::Preparer;
use super::screens;
use super::sidebar;
use super::ui;
use crate::anim::{Content, Director, Instance};
use crate::cache::VideoGrids;
use crate::config::{self, Config};
use crate::grid::GridParams;
use crate::render::atlas::{Atlas, BRAILLE_FONT};
use crate::render::Renderer;
use crate::scene::{Scene, SceneKind};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

const FONT: &[u8] = include_bytes!("../../assets/DejaVuSansMono.ttf");
const PREVIEW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Wait this long after the last edit before restarting or re-preparing.
const SETTLE: Duration = Duration::from_millis(150);

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    egui_state: egui_winit::State,
    egui_rend: egui_wgpu::Renderer,
    preview_view: wgpu::TextureView,
    preview_id: egui::TextureId,
    /// Pixel size of `preview_view`.
    preview_size: (u32, u32),
}

/// What the preview plays: a converted example clip or a built-in scene.
enum Source {
    Clip(VideoGrids),
    Scene(SceneKind),
}

impl Source {
    /// A fresh copy for the director; a scene starts anew for these params.
    fn content(&self, params: &GridParams) -> Content {
        match self {
            Source::Clip(v) => Content::Video(v.clone()),
            Source::Scene(k) => Content::Scene(Scene::new(*k, params, rand::random())),
        }
    }
}

/// The preview's drawing state for the currently prepared example.
struct Preview {
    renderer: Renderer,
    director: Director,
    params: GridParams,
    source: Source,
    /// Cell size of the atlas and grid this preview was built with.
    cell: (u32, u32),
    /// Screen size (pixels) the grid and renderer were built for.
    size: (u32, u32),
}

struct Host {
    path: PathBuf,
    edited: Config,
    saved: Config,
    prev: Config,
    load_error: Option<String>,
    monitors: Result<Vec<crate::monitor::Monitor>, String>,
    /// Footer note after Save (COSMIC screen-off change).
    note: Option<String>,
    /// An open folder picker; sends the chosen folder (None = cancelled).
    folder_pick: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    /// State of the "Check for updates" button.
    update: crate::update::UpdateStatus,
    /// Why the browser could not be opened for the release page, if it failed.
    open_error: Option<String>,
    /// Why clearing or opening the cache or log failed.
    file_error: Option<String>,
    /// Bytes in the video cache and the log, and when they were measured.
    sizes: (u64, u64),
    sizes_at: Option<Instant>,
    /// A running update check; sends its result once.
    update_rx: Option<std::sync::mpsc::Receiver<Result<crate::update::Release, String>>>,
    /// A running download and install; sends its progress.
    update_job: Option<std::sync::mpsc::Receiver<crate::update::UpdateProgress>>,
    /// The new version is installed and starting: leave the event loop.
    exit_requested: bool,
    /// The running check is the silent one started on open, not a pressed one.
    update_auto: bool,
    /// How this copy was installed; found once at start because it runs dpkg or rpm.
    install: crate::update::kind::InstallKind,
    egui_ctx: egui::Context,
    /// The page shown in the settings column.
    tab: ui::Tab,
    gfx: Option<Gfx>,
    preview: Option<Preview>,
    preparer: Option<Preparer>,
    /// The built-in clips, by EXAMPLES index (None: could not be written).
    examples: Vec<Option<PathBuf>>,
    /// What the preview plays: an EXAMPLES index, or past them a SceneKind::ALL index.
    clip: usize,
    /// A scene preview to build (config and screen size) once graphics are up.
    scene_request: Option<(Config, (u32, u32))>,
    /// Distinct connected screen sizes the preview can be laid out for.
    screens: Vec<(u32, u32)>,
    /// The chosen entry of `screens`.
    screen: usize,
    latest_gen: u64,
    /// Generation of the conversion the preview shows now.
    shown_gen: u64,
    /// Config snapshot and screen size per requested generation, oldest first.
    requested: Vec<(u64, Config, (u32, u32))>,
    prep_error: Option<String>,
    pending: Option<(Instant, Change)>,
    fullscreen: bool,
    start: Instant,
    last_frame: Instant,
    next_frame: Instant,
    instances: Vec<Instance>,
}

pub fn run(path: PathBuf) {
    let (cfg, load_error) = match config::load_raw(&path) {
        Ok(c) => (with_os_values(c), None),
        Err(e) => (with_os_values(Config::default()), Some(e)),
    };
    crate::cachedir::tidy_logged(&config::cache_dir());
    let examples: Vec<Option<PathBuf>> = crate::example::EXAMPLES
        .iter()
        .map(|ex| match crate::example::ensure_example(&config::examples_dir(), ex) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("could not write the example clip {}: {e}", ex.file);
                None
            }
        })
        .collect();
    // No example clip could be written: start on the first scene.
    let clip = examples.iter().position(Option::is_some).unwrap_or(crate::example::EXAMPLES.len());
    let preparer = examples.iter().any(Option::is_some).then(Preparer::spawn);
    let now = Instant::now();
    let monitors = crate::platform::list_monitors();
    match &monitors {
        Ok(list) => {
            for m in list {
                eprintln!("settings: monitor \"{}\" ({} {}x{})", m.id, m.connector, m.width, m.height);
            }
        }
        Err(e) => eprintln!("settings: could not list monitors: {e}"),
    }
    let screens = screens::screens(&monitors);
    let screen = screens::default_index(&screens, &monitors, &cfg);
    let egui_ctx = egui::Context::default();
    // Once here: the style lives in the context, and nothing else sets it.
    ui::apply_style(&egui_ctx);
    let mut host = Host {
        path,
        edited: cfg.clone(),
        saved: cfg.clone(),
        prev: cfg,
        load_error,
        monitors,
        note: None,
        folder_pick: None,
        update: crate::update::UpdateStatus::Idle,
        open_error: None,
        file_error: None,
        sizes: (0, 0),
        sizes_at: None,
        update_rx: None,
        update_job: None,
        exit_requested: false,
        update_auto: false,
        install: crate::update::kind::install_kind(),
        egui_ctx,
        tab: ui::Tab::default(),
        gfx: None,
        preview: None,
        prep_error: if preparer.is_none() { Some("example clip unavailable".into()) } else { None },
        preparer,
        examples,
        clip,
        scene_request: None,
        screens,
        screen,
        latest_gen: 0,
        shown_gen: 0,
        requested: Vec::new(),
        pending: None,
        fullscreen: false,
        start: now,
        last_frame: now,
        next_frame: now,
        instances: Vec::new(),
    };
    host.request_prepare();
    // An update that failed in its own process (Windows) leaves its reason in a file; show it once.
    if cfg!(windows)
        && let Some(reason) = crate::update::finish::take_error(&crate::update::finish::error_file())
    {
        let here = crate::update::Release { version: crate::update::CURRENT.into(), url: crate::update::RELEASES_URL.into(), assets: Vec::new() };
        host.update = crate::update::UpdateStatus::UpdateFailed(here, reason);
    }
    // Silent check on open: its result is shown only as a dot when an update is ready.
    host.update_rx = Some(spawn_check());
    host.update_auto = true;
    let event_loop = EventLoop::new().expect("event loop");
    if let Err(e) = event_loop.run_app(&mut host) {
        eprintln!("event loop error: {e}");
    }
}

/// Runs the update check on its own thread (curl blocks, and the preview keeps playing).
fn spawn_check() -> std::sync::mpsc::Receiver<Result<crate::update::Release, String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(crate::update::check());
    });
    rx
}

/// The config with values the system keeps itself: on Windows the
/// screensaver wait time and lock live in Windows' own settings.
fn with_os_values(c: Config) -> Config {
    #[cfg(windows)]
    let c = {
        let mut c = c;
        crate::win::power::apply_saver_values(&mut c, crate::win::power::read_saver_values());
        c
    };
    c
}

fn unsaved(a: &Config, b: &Config) -> bool {
    toml::to_string(a).ok() != toml::to_string(b).ok()
}

impl Host {
    /// Writes the edited settings. False when it failed (the reason is shown on the page).
    fn save(&mut self) -> bool {
        match config::save(&self.path, &self.edited) {
            Ok(()) => {
                self.saved = self.edited.clone();
                self.load_error = None;
                self.note = crate::platform::after_save(&config::normalized(&self.edited));
                true
            }
            Err(e) => {
                self.load_error = Some(format!("could not save: {e}"));
                false
            }
        }
    }

    /// The Update button and the confirm answer.
    fn update_actions(&mut self, actions: &ui::UiActions) {
        if actions.start_update {
            if let crate::update::UpdateStatus::Available(r) = &self.update {
                self.update = crate::update::UpdateStatus::Confirm(r.clone());
            }
        }
        if let (Some(choice), crate::update::UpdateStatus::Confirm(r)) = (actions.confirm_update, &self.update) {
            let release = r.clone();
            let go = match choice {
                ui::ConfirmChoice::Cancel => false,
                ui::ConfirmChoice::SaveAndUpdate => self.save(),
                ui::ConfirmChoice::UpdateWithoutSaving | ui::ConfirmChoice::Update => true,
            };
            if go {
                self.update_job = Some(crate::update::spawn_update(self.install, release.clone()));
                self.update = crate::update::UpdateStatus::Downloading(release);
            } else {
                self.update = crate::update::UpdateStatus::Available(release);
            }
            self.open_error = None;
        }
    }

    /// Reads what the update thread reported and moves the status on. True when the
    /// status changed. Runs from the event loop, not from drawing: a window that gets
    /// no redraws (minimized, on another workspace) must still finish the update.
    fn poll_update_job(&mut self) -> bool {
        let Some(rx) = &self.update_job else { return false };
        let progress = match rx.try_recv() {
            Ok(p) => p,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                crate::update::UpdateProgress::Failed("the update stopped unexpectedly".into())
            }
        };
        let step = crate::update::job_step(&self.update, progress);
        self.exit_requested |= step.exit;
        self.update = step.status;
        if step.finished {
            self.update_job = None;
        }
        true
    }

    fn effective(&self) -> Config {
        config::normalized(&self.edited)
    }

    fn screen_size(&self) -> (u32, u32) {
        self.screens[self.screen]
    }

    /// The scene the preview plays, if one is picked instead of a clip.
    fn scene_choice(&self) -> Option<SceneKind> {
        preview_scene(self.clip)
    }

    fn request_prepare(&mut self) {
        let cfg = self.effective();
        let size = self.screen_size();
        if self.scene_choice().is_some() {
            // Scenes need no conversion: built on the next frame.
            self.scene_request = Some((cfg, size));
            return;
        }
        self.scene_request = None;
        let clip = self.examples.get(self.clip).cloned().flatten();
        if let (Some(p), Some(clip)) = (&self.preparer, clip) {
            self.latest_gen = p.request(clip, GridParams::from_config(&cfg, size.0, size.1), cfg.video_fps);
            self.requested.push((self.latest_gen, cfg, size));
        }
    }

    /// Lay the preview out for screen `i`: a texture of that size, the old
    /// grid dropped (it never draws into the new texture), and a new conversion.
    fn set_screen(&mut self, i: usize) {
        self.screen = i;
        self.preview = None;
        let size = self.screen_size();
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.preview_view = preview_texture(&gfx.device, size);
            gfx.egui_rend.update_egui_texture_from_wgpu_texture(
                &gfx.device,
                &gfx.preview_view,
                wgpu::FilterMode::Linear,
                gfx.preview_id,
            );
            gfx.preview_size = size;
        }
        self.request_prepare();
    }

    fn new_director(cfg: &Config, params: &GridParams, source: &Source) -> Director {
        let mut d = Director::new(
            cfg.cell_width as f32,
            cfg.cell_height as f32,
            params.cols,
            params.rows,
            cfg.timings(),
            rand::random(),
        );
        d.set_next(source.content(params));
        d
    }

    /// Rebuild the preview (grid, atlas, renderer, director) around `source`,
    /// laid out for the config `built` and screen `size`.
    fn build_preview(&mut self, built: &Config, size: (u32, u32), source: Source) {
        let Some(gfx) = &self.gfx else { return };
        // Grid and atlas follow the config the clip was converted with.
        let cell = (built.cell_width, built.cell_height);
        let cfg = preview_config(cell, &self.effective());
        let params = GridParams::from_config(built, size.0, size.1);
        let atlas = Atlas::build(FONT, BRAILLE_FONT, cell.0, cell.1);
        let renderer = Renderer::new(&gfx.device, &gfx.queue, PREVIEW_FORMAT, size.0, size.1, &atlas, cfg.bloom_strength);
        let director = Self::new_director(&cfg, &params, &source);
        self.preview = Some(Preview { renderer, director, params, source, cell, size });
    }

    /// Take a finished conversion and rebuild the preview around it.
    fn accept_prepared(&mut self) {
        if let Some(kind) = self.scene_choice() {
            // A scene is picked: conversions still arriving are dropped.
            if let Some((generation, _)) = self.preparer.as_ref().and_then(|p| p.poll()) {
                take_snapshot(&mut self.requested, generation);
            }
            if self.gfx.is_some()
                && let Some((built, size)) = self.scene_request.take()
                && size == self.screen_size()
            {
                self.prep_error = None;
                self.build_preview(&built, size, Source::Scene(kind));
                self.shown_gen = self.latest_gen;
            }
            return;
        }
        let Some(result) = self.preparer.as_ref().and_then(|p| p.poll()) else { return };
        let (generation, result) = result;
        let Some((built, size)) = take_snapshot(&mut self.requested, generation) else { return };
        if !usable(size, self.screen_size(), generation, self.latest_gen, self.preview.is_some()) {
            return;
        }
        match result {
            Err(e) => self.prep_error = Some(e),
            Ok(clip) => {
                self.prep_error = None;
                if self.gfx.is_none() {
                    return;
                }
                self.build_preview(&built, size, Source::Clip(clip));
                self.shown_gen = generation;
            }
        }
    }

    /// React to edits: glow at once; restarts and re-prepares once edits settle.
    fn apply_changes(&mut self, now: Instant) {
        let change = classify(&self.prev, &self.edited);
        if change != Change::None {
            self.prev = self.edited.clone();
            if change == Change::Instant {
                let cfg = self.effective();
                if let (Some(p), Some(gfx)) = (self.preview.as_mut(), self.gfx.as_ref()) {
                    p.renderer.set_bloom_strength(&gfx.device, &gfx.queue, cfg.bloom_strength);
                }
            } else {
                let strongest = self.pending.map(|(_, c)| c.max(change)).unwrap_or(change);
                self.pending = Some((now, strongest));
            }
        }
        if let Some((t, change)) = self.pending {
            if now - t >= SETTLE {
                self.pending = None;
                let cfg = self.effective();
                match change {
                    Change::Reprepare => self.request_prepare(),
                    _ => {
                        if let Some(p) = self.preview.as_mut() {
                            p.director = Self::new_director(&preview_config(p.cell, &cfg), &p.params, &p.source);
                        }
                    }
                }
                if let (Some(p), Some(gfx)) = (self.preview.as_mut(), self.gfx.as_ref()) {
                    p.renderer.set_bloom_strength(&gfx.device, &gfx.queue, cfg.bloom_strength);
                }
            }
        }
    }

    fn draw_preview(&mut self, now: Instant, dt: f32) {
        let cfg = self.effective();
        let (Some(p), Some(gfx)) = (self.preview.as_mut(), self.gfx.as_ref()) else { return };
        if p.size != gfx.preview_size {
            return;
        }
        if p.director.wants_next() {
            p.director.set_next(p.source.content(&p.params));
        }
        p.director.update(dt);
        self.instances.clear();
        p.director.instances(&mut self.instances);
        crate::colour::recolour(&cfg, &mut self.instances);
        let t = (now - self.start).as_secs_f32();
        let used_w = (p.params.cols * p.cell.0) as f32;
        let used_h = (p.params.rows * p.cell.1) as f32;
        let offset = [
            (p.size.0 as f32 - used_w) / 2.0 + cfg.drift_px * (t / 170.0).sin(),
            (p.size.1 as f32 - used_h) / 2.0 + cfg.drift_px * (t / 230.0).sin(),
        ];
        p.renderer.render(&gfx.device, &gfx.queue, &gfx.preview_view, &self.instances, offset);
    }

    fn ui(&mut self, root: &mut egui::Ui) {
        let Some(gfx) = &self.gfx else { return };
        let (pw, ph) = gfx.preview_size;
        let image = egui::load::SizedTexture::new(gfx.preview_id, [pw as f32, ph as f32]);
        let aspect = ph as f32 / pw as f32;
        // Window width in points: the preview shrinks before the settings do.
        let preview_w = screens::preview_width(root.ctx().content_rect().width());

        if self.fullscreen {
            let mut leave = false;
            egui::CentralPanel::no_frame().show(root, |ui| {
                let avail = ui.available_size();
                let w = avail.x.min(avail.y / aspect);
                ui.centered_and_justified(|ui| {
                    let r = ui.add(egui::Image::from_texture(image).fit_to_exact_size([w, w * aspect].into()).sense(egui::Sense::click()));
                    leave = r.clicked();
                });
            });
            if leave {
                self.set_fullscreen(false);
            }
            return;
        }

        let dirty = unsaved(&self.edited, &self.saved);
        let mut action = None;
        egui::Panel::bottom("footer").show(root, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let save_label = if self.load_error.is_some() { "Overwrite broken config" } else { "Save" };
                action = ui::footer_buttons(ui, save_label, self.update.is_updating());
                if dirty {
                    ui.colored_label(egui::Color32::from_rgb(230, 180, 60), "unsaved changes");
                } else if let Some(n) = &self.note {
                    ui.label(n);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let credit = match (self.scene_choice(), crate::example::EXAMPLES.get(self.clip)) {
                        (Some(kind), _) => format!("Built-in scene: {}", kind.label()),
                        (None, Some(ex)) => format!("Example clip: {}", ex.credit),
                        (None, None) => String::new(),
                    };
                    ui.label(egui::RichText::new(credit).small().weak());
                });
            });
            ui.add_space(4.0);
        });
        let preparing = self.preparer.is_some()
            && (self.pending.is_some() || self.preview.is_none() && self.prep_error.is_none() || self.prep_error.is_none() && self.shown_gen != self.latest_gen);
        let mut go_full = false;
        let mut pick = None;
        let mut pick_screen = None;
        egui::Panel::right("preview").exact_size(preview_w).resizable(false).show(root, |ui| {
            ui.add_space(8.0);
            ui.label(egui::RichText::new("Preview").weak());
            ui.horizontal_wrapped(|ui| {
                let ok: Vec<bool> = self.examples.iter().map(Option::is_some).collect();
                pick = ui::show_picker(ui, self.clip, &ok);
                // Faint dividers before and between screens, but only when every
                // screen fits on this line: once the row wraps, a divider would
                // end up at a line edge.
                let labels: Vec<String> = self.screens.iter().map(|&(w, h)| screens::label(w, h)).collect();
                let measure = |s: &str, style: egui::TextStyle| {
                    ui.painter().layout_no_wrap(s.to_owned(), style.resolve(ui.style()), egui::Color32::WHITE).size().x
                };
                let gap = ui.spacing().item_spacing.x;
                let buttons: f32 = labels.iter().map(|l| measure(l, egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.x + gap).sum();
                let dividers = labels.len() as f32 * (measure("|", egui::TextStyle::Body) + gap);
                let one_line = buttons + dividers <= ui.available_width();
                for (i, text) in labels.into_iter().enumerate() {
                    if one_line {
                        ui.label(egui::RichText::new("|").weak());
                    }
                    if ui.add(egui::Button::selectable(i == self.screen, text)).clicked() && i != self.screen {
                        pick_screen = Some(i);
                    }
                }
            });
            // Rows under the image: spacing, button row, hint line, and a
            // wrapped error line (about three lines) when there is one.
            let below = 8.0 + 30.0 + 8.0 + 20.0 + if self.prep_error.is_some() { 8.0 + 60.0 } else { 0.0 };
            let (w, h) = screens::preview_image_size(ui.available_width(), ui.available_height(), aspect, below);
            ui.add(egui::Image::from_texture(image).fit_to_exact_size([w, h].into()));
            ui.horizontal(|ui| {
                if ui.button("Preview fullscreen").clicked() {
                    go_full = true;
                }
                if preparing {
                    ui.label("updating...");
                }
            });
            if let Some(e) = &self.prep_error {
                ui.colored_label(egui::Color32::from_rgb(230, 90, 90), format!("Preview unavailable: {e}"));
            }
            ui.label(egui::RichText::new("Press Esc or click to leave fullscreen.").small().weak());
        });
        let dot = matches!(self.update, crate::update::UpdateStatus::Available(_));
        egui::Panel::left("tabs").exact_size(220.0).resizable(false).show(root, |ui| sidebar::sidebar(ui, &mut self.tab, dot));
        egui::CentralPanel::default_margins().show(root, |ui| {
            if let Some(e) = &self.load_error {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 90, 90),
                    format!("Your config file could not be read, so defaults are shown. Saving will overwrite it.\n{e}"),
                );
                ui.add_space(8.0);
            }
            let monitors = &self.monitors;
            let platform = ui::Platform::current();
            let tab = self.tab;
            if tab == ui::Tab::Advanced && self.sizes_at.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
                self.sizes = (crate::files::dir_size(&config::prepared_dir()), crate::files::file_size(&config::log_file()));
                self.sizes_at = Some(Instant::now());
            }
            let info = ui::PageInfo { update: &self.update, install: self.install, open_error: self.open_error.as_deref(), sizes: self.sizes, file_error: self.file_error.as_deref(), dirty };
            let actions = egui::ScrollArea::vertical().id_salt(tab.title()).show(ui, |ui| ui::page(ui, tab, &mut self.edited, monitors, platform, &info)).inner;
            if actions.clear_cache {
                self.file_error = crate::files::clear_prepared(&config::prepared_dir()).err().map(|e| format!("Could not clear the cache: {e}"));
                // The preview converts its clip again, as after any change that needs it.
                self.request_prepare();
                self.sizes_at = None;
            }
            if actions.open_log {
                let log = config::log_file();
                self.file_error = if log.exists() { crate::files::open_file(&log).err() } else { Some("There is no log yet.".into()) };
            }
            if actions.clear_log {
                self.file_error = crate::files::clear_log(&config::log_file()).err().map(|e| format!("Could not clear the log: {e}"));
                self.sizes_at = None;
            }
            if actions.browse_folder && self.folder_pick.is_none() {
                // Own thread: the dialog blocks, and the preview keeps playing.
                let (tx, rx) = std::sync::mpsc::channel();
                let start = self.edited.folder.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(rfd::FileDialog::new().set_title("Media folder").set_directory(start).pick_folder());
                });
                self.folder_pick = Some(rx);
            }
            if let Some(rx) = &self.folder_pick {
                match rx.try_recv() {
                    Ok(chosen) => {
                        if let Some(dir) = chosen {
                            self.edited.folder = dir;
                        }
                        self.folder_pick = None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => self.folder_pick = None,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
            }
            if actions.check_updates && !self.update.is_busy() {
                if self.update_rx.is_none() {
                    self.update_rx = Some(spawn_check());
                }
                // A check already running (the silent one on open) now answers the press.
                self.update_auto = false;
                self.update = crate::update::UpdateStatus::Checking;
                self.open_error = None;
            }
            if let Some(rx) = &self.update_rx {
                let target = crate::update::kind::target_for(self.install);
                match rx.try_recv() {
                    // An update has begun meanwhile: the old answer must not replace its status.
                    Ok(_) | Err(std::sync::mpsc::TryRecvError::Disconnected) if self.update.is_busy() => self.update_rx = None,
                    Ok(result) => {
                        self.update = if self.update_auto {
                            let fresh = crate::update::status_from_auto(result, crate::update::CURRENT, target);
                            crate::update::after_auto_check(&self.update, fresh)
                        } else {
                            crate::update::status_from(result, crate::update::CURRENT, target)
                        };
                        self.update_rx = None;
                        ui.ctx().request_repaint();
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        // A silent check that stopped says nothing.
                        self.update = if self.update_auto {
                            crate::update::after_auto_check(&self.update, crate::update::UpdateStatus::Idle)
                        } else {
                            crate::update::UpdateStatus::Failed("the check stopped unexpectedly".into())
                        };
                        self.update_rx = None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
            }
            self.update_actions(&actions);
            if let Some(url) = &actions.open_release {
                self.open_error = crate::update::open_url(url).err();
            }
            if actions.copy_update_command {
                ui.ctx().copy_text(ui::UPDATE_COMMAND.into());
                self.note = Some("Copied.".into());
            }
            if actions.open_windows_settings {
                if let Err(e) = std::process::Command::new("control.exe").arg("desk.cpl,,@screensaver").spawn() {
                    self.note = Some(format!("Could not open Windows screensaver settings: {e}"));
                }
            }
            if actions.test {
                let arg = if platform == ui::Platform::Windows { "/s" } else { "--saver" };
                match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(arg).spawn()) {
                    Ok(_) => self.note = Some("Screensaver started: move the mouse or press a key to close it.".into()),
                    Err(e) => self.note = Some(format!("Could not start the screensaver: {e}")),
                }
            }
        });

        match action {
            Some("save") => {
                self.save();
            }
            Some("revert") => {
                if let Ok(c) = config::load_raw(&self.path).map(with_os_values) {
                    self.edited = c.clone();
                    self.saved = c;
                }
            }
            Some("reset") => self.edited = Config::default(),
            _ => {}
        }
        if go_full {
            self.set_fullscreen(true);
        }
        if let Some(i) = pick {
            self.clip = i;
        }
        if let Some(i) = pick_screen {
            self.set_screen(i);
        } else if pick.is_some() {
            self.request_prepare();
        }
    }

    fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
        if let Some(gfx) = &self.gfx {
            gfx.window.set_fullscreen(if on { Some(Fullscreen::Borderless(None)) } else { None });
        }
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        self.accept_prepared();
        self.apply_changes(now);
        self.draw_preview(now, dt);

        let Some(gfx) = self.gfx.as_mut() else { return };
        let raw = gfx.egui_state.take_egui_input(&gfx.window);
        let ctx = self.egui_ctx.clone();
        let mut out = ctx.run_ui(raw, |ui| self.ui(ui));
        // Taken out and cleared once handled: epaint asserts (debug builds) that
        // a dropped TexturesDelta holds nothing, on every return path.
        let mut textures = std::mem::take(&mut out.textures_delta);
        let free = std::mem::take(&mut textures.free);
        let Some(gfx) = self.gfx.as_mut() else {
            textures.clear();
            return;
        };
        gfx.egui_state.handle_platform_output(&gfx.window, out.platform_output);
        let jobs = ctx.tessellate(out.shapes, out.pixels_per_point);
        for (id, deltas) in &textures.set {
            for delta in deltas {
                gfx.egui_rend.update_texture(&gfx.device, &gfx.queue, *id, delta);
            }
        }
        textures.clear();
        let frame = match gfx.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => {
                gfx.surface.configure(&gfx.device, &gfx.config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [gfx.config.width, gfx.config.height],
            pixels_per_point: out.pixels_per_point,
        };
        let mut enc = gfx.device.create_command_encoder(&Default::default());
        let extra = gfx.egui_rend.update_buffers(&gfx.device, &gfx.queue, &mut enc, &jobs, &sd);
        {
            let mut rp = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            gfx.egui_rend.render(&mut rp, &jobs, &sd);
        }
        gfx.queue.submit(extra.into_iter().chain([enc.finish()]));
        gfx.window.pre_present_notify();
        gfx.queue.present(frame);
        static FIRST: std::sync::Once = std::sync::Once::new();
        FIRST.call_once(|| eprintln!("settings: first frame {} ms after start", crate::logfile::ms_since_start()));
        for id in &free {
            gfx.egui_rend.free_texture(id);
        }
    }

    fn init_gfx(&mut self, el: &ActiveEventLoop) -> Gfx {
        // Wayland does not say which monitor is the main one; the desktop fits
        // the window there.
        let (size, min, maximized) = el
            .primary_monitor()
            .map(|m| m.size().to_logical::<f64>(m.scale_factor()))
            .map_or((screens::WINDOW, screens::MIN_WINDOW, false), |s| screens::window_fit(s.width, s.height));
        let attrs = Window::default_attributes()
            .with_title("ASCII Glow Settings")
            .with_window_icon(crate::icon::window_icon())
            .with_inner_size(winit::dpi::LogicalSize::new(size.0, size.1))
            .with_min_inner_size(winit::dpi::LogicalSize::new(min.0, min.1))
            .with_maximized(maximized)
            // Windows shows a new window white until its first frame:
            // start hidden, draw once, then show (see resumed).
            .with_visible(!cfg!(windows));
        // Wayland app id, so the desktop matches the window to
        // asciiglow-settings.desktop and shows its icon.
        #[cfg(target_os = "linux")]
        let attrs = winit::platform::wayland::WindowAttributesExtWayland::with_name(attrs, "asciiglow-settings", "");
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

        let egui_state = egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(device.limits().max_texture_dimension_2d as usize),
        );
        let mut egui_rend = egui_wgpu::Renderer::new(&device, config.format, egui_wgpu::RendererOptions::default());
        let preview_size = self.screen_size();
        let preview_view = preview_texture(&device, preview_size);
        let preview_id = egui_rend.register_native_texture(&device, &preview_view, wgpu::FilterMode::Linear);
        Gfx { window, surface, device, queue, config, egui_state, egui_rend, preview_view, preview_id, preview_size }
    }
}

impl ApplicationHandler for Host {
    /// Drop the window, GPU state and egui's clipboard while the Wayland
    /// connection still exists: `run_app` closes it before returning, and a
    /// clipboard thread left running after that crashes on exit.
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.gfx = None;
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_none() {
            let gfx = self.init_gfx(el);
            self.gfx = Some(gfx);
            if cfg!(windows) {
                // Draw directly: a hidden window may get no paint messages.
                self.frame();
                if let Some(gfx) = &self.gfx {
                    gfx.window.set_visible(true);
                }
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let Some(gfx) = self.gfx.as_mut() {
            let _ = gfx.egui_state.on_window_event(&gfx.window, &event);
        }
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                if let Some(gfx) = self.gfx.as_mut() {
                    if size.width > 0 && size.height > 0 {
                        gfx.config.width = size.width;
                        gfx.config.height = size.height;
                        gfx.surface.configure(&gfx.device, &gfx.config);
                    }
                }
            }
            WindowEvent::KeyboardInput {
                event: KeyEvent { logical_key: Key::Named(NamedKey::Escape), state: ElementState::Pressed, .. },
                ..
            } if self.fullscreen => self.set_fullscreen(false),
            WindowEvent::RedrawRequested => self.frame(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.poll_update_job() {
            if let Some(gfx) = &self.gfx {
                gfx.window.request_redraw();
            }
        }
        if self.exit_requested {
            el.exit();
            return;
        }
        let now = Instant::now();
        let period = Duration::from_secs_f64(1.0 / self.effective().fps_cap.max(1) as f64);
        if now >= self.next_frame {
            if let Some(gfx) = &self.gfx {
                gfx.window.request_redraw();
            }
            self.next_frame += period;
            if self.next_frame < now {
                self.next_frame = now + period;
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}

/// The off-screen texture the preview renders into, `size` pixels.
fn preview_texture(device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("preview"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PREVIEW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

/// Whether a finished conversion may become the preview: it must be built for
/// the screen size chosen now, and be the newest request unless nothing is shown.
fn usable(built: (u32, u32), current: (u32, u32), generation: u64, latest: u64, showing: bool) -> bool {
    built == current && (generation == latest || !showing)
}

/// The config snapshot and screen size a conversion was requested with. Drops
/// it and any older snapshots, which can no longer arrive as newer results.
fn take_snapshot(requested: &mut Vec<(u64, Config, (u32, u32))>, generation: u64) -> Option<(Config, (u32, u32))> {
    let found = requested.iter().position(|r| r.0 == generation).map(|i| (requested[i].1.clone(), requested[i].2));
    requested.retain(|r| r.0 > generation);
    found
}

/// The scene at preview choice `clip`: indexes past the example clips are scenes.
fn preview_scene(clip: usize) -> Option<SceneKind> {
    clip.checked_sub(crate::example::EXAMPLES.len()).and_then(|i| SceneKind::ALL.get(i).copied())
}

/// The current config, but with the cell size the preview was built with, so
/// the director and layout always match the converted grid and the atlas.
fn preview_config(cell: (u32, u32), current: &Config) -> Config {
    let mut c = current.clone();
    c.cell_width = cell.0;
    c.cell_height = cell.1;
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_w(w: u32) -> Config {
        let mut c = Config::default();
        c.cell_width = w;
        c
    }

    #[test]
    fn snapshot_matches_generation() {
        let mut req = vec![(1, cfg_w(12), (1920, 1080)), (2, cfg_w(16), (3440, 1440)), (3, cfg_w(20), (1920, 1080))];
        let (c, size) = take_snapshot(&mut req, 2).unwrap();
        assert_eq!((c.cell_width, size), (16, (3440, 1440)));
        assert_eq!(req.iter().map(|r| r.0).collect::<Vec<_>>(), vec![3]);
        assert!(take_snapshot(&mut req, 1).is_none());
    }

    #[test]
    fn usable_needs_current_size() {
        let a = (3440, 1440);
        let b = (1920, 1080);
        // Newest request for the current size.
        assert!(usable(a, a, 5, 5, true));
        // Older request: only while nothing is shown.
        assert!(!usable(a, a, 4, 5, true));
        assert!(usable(a, a, 4, 5, false));
        // Built for another screen size: never, even with nothing shown
        // (the preview is dropped on a screen switch, so `showing` is false).
        assert!(!usable(a, b, 4, 5, false));
        assert!(!usable(a, b, 5, 5, true));
    }

    #[test]
    fn preview_choices_past_the_clips_are_scenes() {
        let n = crate::example::EXAMPLES.len();
        assert_eq!(preview_scene(0), None);
        assert_eq!(preview_scene(n - 1), None);
        assert_eq!(preview_scene(n), Some(SceneKind::Plasma));
        assert_eq!(preview_scene(n + 2), Some(SceneKind::Rain));
        assert_eq!(preview_scene(n + 3), None);
    }

    #[test]
    fn preview_keeps_built_cell_size() {
        let mut cur = cfg_w(20);
        cur.cell_height = 30;
        cur.fade_secs = 0.3;
        let c = preview_config((12, 20), &cur);
        assert_eq!((c.cell_width, c.cell_height), (12, 20));
        assert_eq!(c.fade_secs, 0.3);
    }
}
