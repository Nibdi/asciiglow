//! The settings controls, each with a one-line explanation.

use super::outputs::toggle;
use crate::config::{Config, DEFAULT_RAMP};
use crate::files;
use crate::monitor::Monitor;
use crate::scene::SceneKind;
use crate::update::{self, LinuxInstall, UpdateStatus};
use egui::{RichText, Slider, TextStyle, Ui};
use std::path::PathBuf;

const RAMP_MEDIUM: &str = " .:-=+*%#@&$WM8B";
const RAMP_LONG: &str = " .'`^\",:;Il!i><~+_-?][}{1)(|\\/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$";

fn help(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().weak());
    ui.add_space(6.0);
}

/// Room kept right of the rail for the value box and the gap before it.
const VALUE_BOX: f32 = 110.0;

/// The setting name on its own line, then the slider across the full column
/// with its value box at the end, then the help text.
fn row(ui: &mut Ui, label: &str, text: &str, widget: impl FnOnce(&mut Ui)) {
    ui.label(label);
    ui.scope(|ui| {
        let rail = (ui.available_width() - VALUE_BOX).max(100.0);
        ui.spacing_mut().slider_width = rail;
        widget(ui);
    });
    help(ui, text);
}

fn slider(ui: &mut Ui, label: &str, text: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, suffix: &str) {
    row(ui, label, text, |ui| {
        ui.add(Slider::new(v, range).suffix(suffix));
    });
}

fn percent(ui: &mut Ui, label: &str, text: &str, v: &mut f32, max: f32) {
    row(ui, label, text, |ui| {
        ui.add(
            Slider::new(v, 0.0..=max)
                .custom_formatter(|n, _| format!("{:.0}%", n * 100.0))
                .custom_parser(|s| s.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|n| n / 100.0)),
        );
    });
}

fn whole(ui: &mut Ui, label: &str, text: &str, v: &mut u32, range: std::ops::RangeInclusive<u32>, suffix: &str) {
    row(ui, label, text, |ui| {
        ui.add(Slider::new(v, range).suffix(suffix));
    });
}

/// Which system the settings are for: Windows sets wait time and lock itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Platform {
    #[cfg_attr(windows, allow(dead_code))]
    Linux,
    #[cfg_attr(not(windows), allow(dead_code))]
    Windows,
}

impl Platform {
    pub fn current() -> Platform {
        if cfg!(windows) { Platform::Windows } else { Platform::Linux }
    }
}

/// What the Advanced and About pages show besides the settings themselves.
pub struct PageInfo<'a> {
    pub update: &'a UpdateStatus,
    /// Why the browser could not be opened for the release page.
    pub open_error: Option<&'a str>,
    /// Bytes used by the video cache and by the log.
    pub sizes: (u64, u64),
    /// Why clearing or opening the cache or log failed.
    pub file_error: Option<&'a str>,
}

/// Buttons pressed this frame.
#[derive(Default)]
pub struct UiActions {
    pub test: bool,
    pub open_windows_settings: bool,
    pub browse_folder: bool,
    pub check_updates: bool,
    /// A release page to open in the browser.
    pub open_release: Option<String>,
    pub copy_update_command: bool,
    pub clear_cache: bool,
    pub open_log: bool,
    pub clear_log: bool,
}

/// What a Linux user runs in their asciiglow folder to update.
pub const UPDATE_COMMAND: &str = "git pull && ./install.sh";

/// What is planned, shown on the About page.
pub const COMING_NEXT: &str = "Planned for 0.6: download clips from a link, with automatic splitting into shots. Later: X11 support on Linux, live wallpaper mode, your own animations.";

/// Accent red, used for the selected tab, filled sliders and the Save button.
pub const ACCENT: egui::Color32 = egui::Color32::from_rgb(212, 32, 63);

/// The settings window's text sizes and colours. Call once at start-up.
pub fn apply_style(ctx: &egui::Context) {
    // The sidebar colours are dark-only. A fixed preference also makes egui
    // ignore the OS theme, including later ThemeChanged events.
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        for (text_style, size) in [
            (TextStyle::Body, 17.0),
            (TextStyle::Button, 17.0),
            (TextStyle::Small, 14.0),
            (TextStyle::Heading, 28.0),
        ] {
            if let Some(font) = style.text_styles.get_mut(&text_style) {
                font.size = size;
            }
        }
        style.visuals.selection.bg_fill = ACCENT;
        style.visuals.slider_trailing_fill = true;
        style.spacing.item_spacing.y = 8.0;
    });
}

/// The six pages of the settings window, one per sidebar tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Look,
    Motion,
    Framing,
    Screensaver,
    Advanced,
    About,
}

impl Tab {
    pub const ALL: [Tab; 6] = [Tab::Look, Tab::Motion, Tab::Framing, Tab::Screensaver, Tab::Advanced, Tab::About];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Look => "Look",
            Tab::Motion => "Motion",
            Tab::Framing => "Framing",
            Tab::Screensaver => "Screensaver",
            Tab::Advanced => "Advanced",
            Tab::About => "About",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Tab::Look => "How the letters and glow look.",
            Tab::Motion => "Transitions between items and movement while they play.",
            Tab::Framing => "How items are sized and placed on the screen.",
            Tab::Screensaver => "When it starts and where it shows. Not shown in the preview.",
            Tab::Advanced => "Files, timing and performance. Not shown in the preview, except video frame rate.",
            Tab::About => "Version, updates and what's coming.",
        }
    }
}

/// Draw one tab's page. Edits go straight into `c`.
pub fn page(ui: &mut Ui, tab: Tab, c: &mut Config, monitors: &Result<Vec<Monitor>, String>, platform: Platform, info: &PageInfo) -> UiActions {
    ui.heading(tab.title());
    ui.label(RichText::new(tab.subtitle()).weak());
    ui.add_space(18.0);
    let mut actions = UiActions::default();
    match tab {
        Tab::Look => look(ui, c),
        Tab::Motion => motion(ui, c),
        Tab::Framing => framing(ui, c),
        Tab::Screensaver => actions = screensaver(ui, c, monitors, platform),
        Tab::Advanced => actions = advanced(ui, c, info),
        Tab::About => actions = about(ui, platform, info),
    }
    actions
}

fn look(ui: &mut Ui, c: &mut Config) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Colour");
        ui.radio_value(&mut c.colour_style, "clip".to_string(), "Clip colours");
        ui.radio_value(&mut c.colour_style, "green".to_string(), "Green terminal");
        ui.radio_value(&mut c.colour_style, "amber".to_string(), "Amber CRT");
        ui.radio_value(&mut c.colour_style, "white".to_string(), "Plain white");
        let custom = c.colour_style == "custom";
        if ui.selectable_label(custom, "Pick colour").clicked() {
            c.colour_style = "custom".to_string();
        }
        if egui::widgets::color_picker::color_edit_button_srgb(ui, &mut c.custom_colour).changed() {
            c.colour_style = "custom".to_string();
        }
    });
    help(ui, "Draw every letter in the clip's own colours, or in one colour like an old terminal.");
    ui.add_enabled_ui(!c.braille, |ui| {
        ui.label("Characters (thin to dense)");
        ui.add(egui::TextEdit::singleline(&mut c.ramp).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if ui.button("Short (10)").clicked() {
                c.ramp = DEFAULT_RAMP.to_string();
            }
            if ui.button("Medium (16)").clicked() {
                c.ramp = RAMP_MEDIUM.to_string();
            }
            if ui.button("Long (70)").clicked() {
                c.ramp = RAMP_LONG.to_string();
            }
        });
        help(ui, "The letters used, from darkest to brightest. Dark spots get the first ones, bright spots the last. A longer list gives smoother shading but busier-looking letters.");
    });
    ui.checkbox(&mut c.braille, "Braille dots");
    help(ui, "Draws each letter box as 8 small dots instead of a letter. Sharper outlines, less of a text look.");
    slider(ui, "Brightness threshold", "Parts darker than this stay empty. Raise it to hide a dim background.", &mut c.threshold, 0.0..=0.5, "");
    slider(ui, "Glow", "How much light spreads around bright letters. 0 gives crisp letters with no glow.", &mut c.bloom_strength, 0.0..=2.0, "");
    whole(ui, "Cell width", "Width of each letter's box in pixels. Smaller boxes fit more, smaller letters on the screen.", &mut c.cell_width, 6..=32, " px");
    whole(ui, "Cell height", "Height of each letter's box in pixels.", &mut c.cell_height, 8..=48, " px");
}

fn motion(ui: &mut Ui, c: &mut Config) {
    ui.horizontal(|ui| {
        ui.label("Transition");
        ui.radio_value(&mut c.transition, "fade".to_string(), "Fade");
        ui.radio_value(&mut c.transition, "swarm".to_string(), "Swarm");
    });
    help(ui, "How one item changes to the next. Fade: it fades out and the next fades in. Swarm: letters fly in to build it, then scatter away.");
    let swarm = c.transition.eq_ignore_ascii_case("swarm");
    ui.add_enabled_ui(!swarm, |ui| {
        slider(ui, "Fade length", "Seconds each fade in and fade out takes.", &mut c.fade_secs, 0.05..=3.0, " s");
    });
    ui.add_enabled_ui(swarm, |ui| {
        slider(ui, "Assemble time", "Swarm only: seconds the letters take to fly in and build the picture.", &mut c.assemble_secs, 0.5..=10.0, " s");
        slider(ui, "Scatter time", "Swarm only: seconds the letters take to drift away.", &mut c.scatter_secs, 0.5..=10.0, " s");
    });
    slider(ui, "Letter hold", "Videos and scenes only: the shortest time a letter stays before it may change. Higher looks calmer, 0 updates every frame.", &mut c.glyph_hold_secs, 0.0..=3.0, " s");
    percent(ui, "Letter hold variation", "Makes each letter's hold randomly up to this much shorter or longer, so letters don't all change at once.", &mut c.glyph_hold_jitter, 1.0);
    slider(ui, "Drift", "The picture slowly wanders up to this far, so the same pixels aren't lit for hours. Helps against burn-in on OLED screens.", &mut c.drift_px, 0.0..=30.0, " px");
    scenes(ui, c);
}

/// One checkbox per built-in scene; the list keeps the scenes' own order.
fn scenes(ui: &mut Ui, c: &mut Config) {
    ui.label("Built-in scenes");
    ui.horizontal(|ui| {
        for kind in SceneKind::ALL {
            let was = c.scenes.iter().any(|id| SceneKind::from_id(id) == Some(kind));
            let mut on = was;
            if ui.checkbox(&mut on, kind.label()).changed() && on != was {
                let mut ticked: Vec<SceneKind> = c.scenes.iter().filter_map(|id| SceneKind::from_id(id)).collect();
                if on {
                    ticked.push(kind);
                } else {
                    ticked.retain(|k| *k != kind);
                }
                c.scenes = SceneKind::ALL.into_iter().filter(|k| ticked.contains(k)).map(|k| k.id().to_string()).collect();
            }
        }
    });
    help(ui, "Animations ASCII Glow draws itself. Ticked ones play between your clips.");
}

fn framing(ui: &mut Ui, c: &mut Config) {
    ui.horizontal(|ui| {
        ui.label("Zoom to fill");
        ui.radio_value(&mut c.zoom_fill, "auto".to_string(), "Auto");
        ui.radio_value(&mut c.zoom_fill, "always".to_string(), "Always");
        ui.radio_value(&mut c.zoom_fill, "off".to_string(), "Off");
    });
    help(ui, "For videos narrower than the screen. Auto zooms in only when the video's content reaches its left or right edge. Zooming in cuts off some of the top and bottom.");
    percent(ui, "Zoom edge share", "Auto only: how much of a side edge the content must cover before it zooms in. Lower zooms more videos.", &mut c.zoom_edge, 1.0);
    percent(ui, "Too-big limit", "Items covering more of the screen than this get shrunk and edge-faded by the settings below.", &mut c.coverage_limit, 1.0);
    percent(ui, "Too-big scale", "The size too-big items are shrunk to. 100% keeps them full size.", &mut c.too_big_scale, 1.0);
    percent(ui, "Edge margin", "Too-big items: empty border kept between the item and the screen edge. 0 for none.", &mut c.edge_margin, 0.4);
    percent(ui, "Edge fade", "Too-big items: how far the fade at their edges reaches inward. 0 for a hard edge.", &mut c.fade_width, 0.5);
}

fn advanced(ui: &mut Ui, c: &mut Config, info: &PageInfo) -> UiActions {
    let mut actions = UiActions::default();
    let mut folder = c.folder.to_string_lossy().to_string();
    ui.horizontal(|ui| {
        ui.label("Media folder");
        if ui.text_edit_singleline(&mut folder).changed() {
            c.folder = PathBuf::from(&folder);
        }
        actions.browse_folder = ui.button("Browse...").clicked();
    });
    help(ui, "The folder of pictures and videos the screensaver plays.");
    slider(ui, "Picture hold", "Pictures and built-in scenes: seconds each stays on the screen.", &mut c.hold_secs, 1.0..=60.0, " s");
    slider(ui, "Max video length", "Only the first this-many seconds of a longer video are used.", &mut c.max_video_secs, 5.0..=300.0, " s");
    whole(ui, "Video frame rate", "Frames per second taken from each video. Lower uses less memory.", &mut c.video_fps, 5..=60, " fps");
    whole(ui, "Frame rate cap", "The most times per second the screen is redrawn.", &mut c.fps_cap, 15..=175, " fps");
    let mut mb = c.cache_max_mb as u32;
    whole(ui, "Cache size", "Disk space for prepared videos. The oldest are removed when it's full.", &mut mb, 100..=20000, " MB");
    c.cache_max_mb = mb as u64;
    let (cache_bytes, log_bytes) = info.sizes;
    ui.horizontal(|ui| {
        ui.label(format!("Video cache: {} of {} MB", files::human(cache_bytes), c.cache_max_mb));
        actions.clear_cache = ui.button("Clear cache").clicked();
    });
    help(ui, "Prepared copies of your videos. Clearing is safe: they are made again when needed.");
    ui.horizontal(|ui| {
        ui.label(format!("Log: {}", files::human(log_bytes)));
        actions.open_log = ui.button("Open log").clicked();
        actions.clear_log = ui.button("Clear log").clicked();
    });
    help(ui, "A text file with what ASCII Glow did, for troubleshooting.");
    if let Some(e) = info.file_error {
        help(ui, e);
    }
    actions
}

fn about(ui: &mut Ui, platform: Platform, info: &PageInfo) -> UiActions {
    let mut actions = UiActions::default();
    ui.label(RichText::new("ASCII Glow").size(22.0).strong());
    ui.label("A GPU-rendered ASCII art screensaver for Linux and Windows.");
    update_section(ui, platform, info.update, info.open_error, update::linux_install(&std::env::current_exe().unwrap_or_default()), &mut actions);
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button("GitHub page").clicked() {
            actions.open_release = Some(update::GITHUB_URL.to_string());
        }
        if ui.button("All releases").clicked() {
            actions.open_release = Some(update::RELEASES_URL.to_string());
        }
    });
    // The update section shows this itself while an update is offered.
    if let (Some(e), false) = (info.open_error, matches!(info.update, UpdateStatus::Available(_))) {
        help(ui, &format!("Could not open the browser: {e}"));
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.label("MIT licence. Example clips from Pexels, font DejaVu (see Credits).");
        if ui.button("Credits").clicked() {
            actions.open_release = Some(update::CREDITS_URL.to_string());
        }
    });
    ui.add_space(12.0);
    ui.label(RichText::new("Coming next").strong());
    help(ui, COMING_NEXT);
    actions
}

fn update_section(ui: &mut Ui, platform: Platform, status: &UpdateStatus, open_error: Option<&str>, install: LinuxInstall, actions: &mut UiActions) {
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.label(format!("Version {}", update::CURRENT));
        let idle = !matches!(status, UpdateStatus::Checking);
        actions.check_updates = ui.add_enabled(idle, egui::Button::new("Check for updates")).clicked();
    });
    match status {
        UpdateStatus::Idle => {}
        UpdateStatus::Checking => help(ui, "Checking..."),
        UpdateStatus::Latest => help(ui, "You have the latest version."),
        UpdateStatus::Failed(reason) => help(ui, &format!("Could not check for updates: {reason}")),
        UpdateStatus::Available(release) => {
            ui.label(format!("Version {} is out.", release.version));
            match platform {
                Platform::Windows => {
                    if ui.button("Open download page").clicked() {
                        actions.open_release = Some(release.url.clone());
                    }
                }
                Platform::Linux => match install {
                    LinuxInstall::Package => {
                        help(ui, "Download the new .deb or .rpm from the release page.");
                        if ui.button("Open release page").clicked() {
                            actions.open_release = Some(release.url.clone());
                        }
                    }
                    LinuxInstall::Source => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(UPDATE_COMMAND).monospace());
                            actions.copy_update_command = ui.button("Copy").clicked();
                        });
                        help(ui, "Run this in your asciiglow folder.");
                        if ui.button("Notes for this version").clicked() {
                            actions.open_release = Some(release.url.clone());
                        }
                    }
                },
            }
            if let Some(e) = open_error {
                help(ui, &format!("Could not open the browser: {e}"));
            }
        }
    }
}

fn screensaver(ui: &mut Ui, c: &mut Config, monitors: &Result<Vec<Monitor>, String>, platform: Platform) -> UiActions {
    let mut actions = UiActions::default();
    if platform == Platform::Linux {
        slider(ui, "Start after", "Minutes without mouse or keyboard input before the screensaver starts. Playing videos and games hold it off.", &mut c.idle_minutes, 1.0..=60.0, " min");
    }
    slider(ui, "Blank after", "After this many minutes the screensaver goes black, so the screens can turn off.", &mut c.saver_minutes, 5.0..=120.0, " min");
    #[cfg(target_os = "linux")]
    if platform == Platform::Linux && crate::screen_off::taken_over() {
        if crate::screen_off::omarchy_taken_over() {
            help(ui, crate::screen_off::OMARCHY_SETTINGS_NOTE);
        } else {
            help(ui, "ASCII Glow keeps your desktop's screen-off time in step with this. Removing ASCII Glow puts your old time back.");
        }
    }
    match platform {
        Platform::Linux => {
            ui.checkbox(&mut c.lock_on_close, "Lock when the screensaver closes");
            help(ui, "Closing the screensaver then shows the lock screen and asks for your password.");
        }
        Platform::Windows => {
            actions.open_windows_settings = ui.button("Open Windows screensaver settings").clicked();
            help(ui, "The wait time and lock are set in Windows' own screensaver settings.");
        }
    }
    ui.checkbox(&mut c.blank_other_outputs, "Black out monitors without the screensaver");
    help(ui, "Monitors not showing the screensaver turn black while it runs. Off leaves them showing the desktop.");

    ui.label("Monitors");
    match monitors {
        Err(e) => {
            ui.label(RichText::new(format!("Could not list monitors: {e}")).weak());
        }
        Ok(list) => {
            let connected: Vec<String> = list.iter().map(|m| m.id.clone()).collect();
            for m in list {
                ui.horizontal(|ui| {
                    ui.label(&m.id);
                    ui.label(RichText::new(format!("{} {}x{}", m.connector, m.width, m.height)).small().weak());
                });
                let mut on = c.animates(&m.id);
                if ui.checkbox(&mut on, "Show screensaver").changed() {
                    c.saver_outputs = toggle(&c.saver_outputs, &connected, &m.id, on);
                }
                ui.add_space(4.0);
            }
            let missing: Vec<String> = c
                .saver_outputs
                .iter()
                .filter(|id| !connected.iter().any(|k| k.eq_ignore_ascii_case(id)))
                .cloned()
                .collect();
            for id in missing {
                ui.label(format!("{id} (not connected)"));
                let mut on = true;
                if ui.checkbox(&mut on, "Show screensaver").changed() {
                    c.saver_outputs = toggle(&c.saver_outputs, &connected, &id, on);
                }
                ui.add_space(4.0);
            }
        }
    }
    help(ui, "Ticked monitors show the screensaver. With all of them ticked, monitors you connect later show it too.");
    actions.test = ui.button("Test screensaver").clicked();
    help(ui, "Starts the screensaver now, without locking. Move the mouse or press a key to close it.");
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::Release;

    fn monitor(id: &str, conn: &str) -> Monitor {
        Monitor { id: id.into(), connector: conn.into(), width: 1920, height: 1080 }
    }

    /// Lay the settings out in a tall virtual screen; return all drawn text.
    fn draw(c: &mut Config, monitors: &Result<Vec<Monitor>, String>, tab: Tab) -> (Vec<String>, ()) {
        draw_on(c, monitors, tab, Platform::Linux)
    }

    fn draw_on(c: &mut Config, monitors: &Result<Vec<Monitor>, String>, tab: Tab, platform: Platform) -> (Vec<String>, ()) {
        draw_update(c, monitors, tab, platform, &UpdateStatus::Idle, None)
    }

    fn draw_update(
        c: &mut Config,
        monitors: &Result<Vec<Monitor>, String>,
        tab: Tab,
        platform: Platform,
        update: &UpdateStatus,
        open_error: Option<&str>,
    ) -> (Vec<String>, ()) {
        draw_info(c, monitors, tab, platform, update, open_error, None)
    }

    fn draw_info(
        c: &mut Config,
        monitors: &Result<Vec<Monitor>, String>,
        tab: Tab,
        platform: Platform,
        update: &UpdateStatus,
        open_error: Option<&str>,
        file_error: Option<&str>,
    ) -> (Vec<String>, ()) {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 6000.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let info = PageInfo { update, open_error, sizes: (217 * 1024 * 1024, 4096), file_error };
            page(ui, tab, c, monitors, platform, &info);
        });
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for s in out.shapes {
            collect(&s.shape, &mut texts);
        }
        (texts, ())
    }

    fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }

    #[test]
    fn slider_labels_are_drawn_and_fit_a_narrow_column() {
        let ctx = egui::Context::default();
        apply_style(&ctx);
        let width = 640.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 6000.0))),
            ..Default::default()
        };
        let mut c = Config::default();
        let mons = Ok(Vec::new());
        let mut shapes = Vec::new();
        for tab in [Tab::Look, Tab::Motion, Tab::Framing, Tab::Advanced, Tab::About] {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                egui::CentralPanel::default_margins().show(ui, |ui| {
                    page(ui, tab, &mut c, &mons, Platform::Linux, &PageInfo { update: &UpdateStatus::Idle, open_error: None, sizes: (0, 0), file_error: None });
                });
            });
            out.textures_delta.clear();
            shapes.extend(out.shapes);
        }
        let mut texts = Vec::new();
        for s in &shapes {
            collect(&s.shape, &mut texts);
        }
        for label in ["Brightness threshold", "Glow", "Cell width", "Video frame rate", "Cache size"] {
            assert!(texts.iter().any(|t| t == label), "missing {label}: {texts:?}");
        }
        for s in &shapes {
            assert_fits(&s.shape, width);
        }
    }

    fn assert_fits(shape: &egui::Shape, width: f32) {
        match shape {
            egui::Shape::Text(t) if !t.galley.text().is_empty() => {
                let r = shape.visual_bounding_rect();
                assert!(r.max.x <= width, "text {:?} reaches {} of {width}", t.galley.text(), r.max.x);
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| assert_fits(s, width)),
            _ => {}
        }
    }

    #[test]
    fn look_has_colour_choices() {
        let mut c = Config::default();
        let (texts, _) = draw(&mut c, &Ok(Vec::new()), Tab::Look);
        for want in ["Colour", "Clip colours", "Green terminal", "Amber CRT", "Plain white", "Pick colour"] {
            assert!(texts.iter().any(|t| t == want), "missing {want}: {texts:?}");
        }
    }

    #[test]
    fn motion_has_scene_checkboxes() {
        let mut c = Config::default();
        let (texts, _) = draw(&mut c, &Ok(Vec::new()), Tab::Motion);
        for want in ["Built-in scenes", "Plasma", "Fire", "Falling code"] {
            assert!(texts.iter().any(|t| t == want), "missing {want}: {texts:?}");
        }
    }

    #[test]
    fn letter_hold_help_mentions_scenes() {
        let mut c = Config::default();
        let (texts, _) = draw(&mut c, &Ok(Vec::new()), Tab::Motion);
        let want = "Videos and scenes only: the shortest time a letter stays before it may change. Higher looks calmer, 0 updates every frame.";
        assert!(texts.iter().any(|t| t == want), "{texts:?}");
        assert!(!texts.iter().any(|t| t.starts_with("Videos only")), "{texts:?}");
    }

    #[test]
    fn picture_hold_help_mentions_scenes() {
        let mut c = Config::default();
        let (texts, _) = draw(&mut c, &Ok(Vec::new()), Tab::Advanced);
        let want = "Pictures and built-in scenes: seconds each stays on the screen.";
        assert!(texts.iter().any(|t| t == want), "{texts:?}");
        assert!(!texts.iter().any(|t| t.starts_with("Pictures only")), "{texts:?}");
    }

    #[test]
    fn look_has_braille_checkbox() {
        let mut c = Config::default();
        let (texts, _) = draw(&mut c, &Ok(Vec::new()), Tab::Look);
        assert!(texts.iter().any(|t| t == "Braille dots"), "{texts:?}");
    }

    #[test]
    fn screensaver_section_lists_monitors() {
        let mut c = Config::default();
        c.saver_outputs = vec!["Microstep MAG 341C OLED".into(), "Gone Monitor".into()];
        let mons = Ok(vec![monitor("Microstep MAG 341C OLED", "DP-4"), monitor("PNP(BNQ) BenQ G2450H", "DP-3")]);
        let (texts, _) = draw(&mut c, &mons, Tab::Screensaver);
        let has = |s: &str| texts.iter().any(|t| t.contains(s));
        assert!(has("Screensaver"), "{texts:?}");
        assert!(has("Microstep MAG 341C OLED") && has("PNP(BNQ) BenQ G2450H"));
        assert!(has("Gone Monitor (not connected)"));
        assert_eq!(texts.iter().filter(|t| t.as_str() == "Show screensaver").count(), 3);
        assert!(has("Test screensaver"));
    }

    #[test]
    fn listing_error_is_shown() {
        let mut c = Config::default();
        let (texts, _) = draw(&mut c, &Err("no Wayland display".into()), Tab::Screensaver);
        assert!(texts.iter().any(|t| t.contains("Could not list monitors: no Wayland display")));
    }

    #[test]
    fn windows_section_hides_start_and_lock() {
        let mut c = Config::default();
        let (texts, _) = draw_on(&mut c, &Ok(vec![monitor("Display1", "Display1")]), Tab::Screensaver, Platform::Windows);
        let has = |s: &str| texts.iter().any(|t| t.contains(s));
        assert!(!has("Start after"), "{texts:?}");
        assert!(!has("Lock when the screensaver closes"));
        assert!(has("Blank after") && has("Test screensaver"));
    }

    #[test]
    fn windows_section_has_settings_button() {
        let mut c = Config::default();
        let (texts, _) = draw_on(&mut c, &Ok(vec![]), Tab::Screensaver, Platform::Windows);
        assert!(texts.iter().any(|t| t == "Open Windows screensaver settings"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "The wait time and lock are set in Windows' own screensaver settings."));
    }

    #[test]
    fn linux_section_unchanged() {
        let mut c = Config::default();
        let (texts, _) = draw(&mut c, &Ok(vec![]), Tab::Screensaver);
        let has = |s: &str| texts.iter().any(|t| t.contains(s));
        assert!(has("Start after") && has("Blank after") && has("Lock when the screensaver closes"), "{texts:?}");
        assert!(!has("Open Windows screensaver settings"));
    }

    #[test]
    fn media_folder_has_browse_button() {
        let mut c = Config::default();
        let (texts, _) = draw(&mut c, &Ok(vec![]), Tab::Advanced);
        assert!(texts.iter().any(|t| t == "Browse..."), "{texts:?}");
    }

    fn about_texts(platform: Platform, status: &UpdateStatus) -> Vec<String> {
        about_texts_err(platform, status, None)
    }

    fn about_texts_err(platform: Platform, status: &UpdateStatus, open_error: Option<&str>) -> Vec<String> {
        let mut c = Config::default();
        draw_update(&mut c, &Ok(vec![]), Tab::About, platform, status, open_error).0
    }

    #[test]
    fn advanced_shows_cache_and_log() {
        let mut c = Config::default();
        let texts = draw(&mut c, &Ok(vec![]), Tab::Advanced).0;
        for want in ["Video cache: 217 MB of 2048 MB", "Clear cache", "Log: 4 KB", "Open log", "Clear log"] {
            assert!(texts.iter().any(|t| t == want), "missing {want:?} in {texts:?}");
        }
        assert!(texts.iter().any(|t| t.starts_with("Prepared copies of your videos")), "{texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("A text file with what ASCII Glow did")), "{texts:?}");
    }

    #[test]
    fn file_error_is_shown() {
        let mut c = Config::default();
        let (texts, _) = draw_info(&mut c, &Ok(vec![]), Tab::Advanced, Platform::Linux, &UpdateStatus::Idle, None, Some("Could not clear the cache: x"));
        assert!(texts.iter().any(|t| t == "Could not clear the cache: x"), "{texts:?}");
    }

    fn release() -> UpdateStatus {
        UpdateStatus::Available(Release { version: "9.9.9".into(), url: "u".into() })
    }

    #[test]
    fn about_shows_version_and_check() {
        let texts = about_texts(Platform::Linux, &UpdateStatus::Idle);
        let has = |s: &str| texts.iter().any(|t| t == s);
        assert!(has(&format!("Version {}", update::CURRENT)), "{texts:?}");
        assert!(has("Check for updates"), "{texts:?}");
        // Idle shows no result line.
        assert!(!texts.iter().any(|t| t.contains("Checking") || t.contains("latest version") || t.contains("is out") || t.contains("Could not check")));
        // Other pages do not show the section.
        let mut c = Config::default();
        let other = draw(&mut c, &Ok(vec![]), Tab::Look).0;
        assert!(!other.iter().any(|t| t == "Check for updates"));
    }

    #[test]
    fn advanced_has_no_update_check() {
        let mut c = Config::default();
        let texts = draw(&mut c, &Ok(vec![]), Tab::Advanced).0;
        assert!(!texts.iter().any(|t| t == "Check for updates" || t.starts_with("Version ")), "{texts:?}");
    }

    #[test]
    fn about_has_version_updates_and_links() {
        let texts = about_texts(Platform::Linux, &UpdateStatus::Idle);
        let has = |s: &str| texts.iter().any(|t| t == s);
        for want in [
            format!("Version {}", update::CURRENT),
            "ASCII Glow".to_string(),
            "A GPU-rendered ASCII art screensaver for Linux and Windows.".to_string(),
            "Check for updates".to_string(),
            "GitHub page".to_string(),
            "All releases".to_string(),
            "MIT licence. Example clips from Pexels, font DejaVu (see Credits).".to_string(),
            "Credits".to_string(),
            "Coming next".to_string(),
            COMING_NEXT.to_string(),
        ] {
            assert!(has(&want), "missing {want:?} in {texts:?}");
        }
        assert!(!texts.iter().any(|t| t.to_lowercase().contains("clock")), "{texts:?}");
        assert!(!COMING_NEXT.contains(['\u{2013}', '\u{2014}']));
    }

    #[test]
    fn link_buttons_open_the_repo_pages() {
        assert_eq!(update::GITHUB_URL, "https://github.com/Nibdi/asciiglow");
        assert_eq!(update::RELEASES_URL, "https://github.com/Nibdi/asciiglow/releases");
        assert_eq!(update::CREDITS_URL, "https://github.com/Nibdi/asciiglow/blob/main/assets/CREDITS.md");
    }

    #[test]
    fn open_error_shows_on_about_without_an_update() {
        let texts = about_texts_err(Platform::Linux, &UpdateStatus::Idle, Some("x"));
        assert_eq!(texts.iter().filter(|t| *t == "Could not open the browser: x").count(), 1, "{texts:?}");
        let texts = about_texts_err(Platform::Linux, &release(), Some("x"));
        assert_eq!(texts.iter().filter(|t| *t == "Could not open the browser: x").count(), 1, "{texts:?}");
    }

    #[test]
    fn checking_shows_progress() {
        let texts = about_texts(Platform::Linux, &UpdateStatus::Checking);
        assert!(texts.iter().any(|t| t == "Checking..."), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Check for updates"));
    }

    #[test]
    fn update_available_linux_and_windows() {
        let status = release();
        let linux = about_texts(Platform::Linux, &status);
        let has = |texts: &[String], s: &str| texts.iter().any(|t| t == s);
        assert!(has(&linux, "Version 9.9.9 is out."), "{linux:?}");
        assert!(has(&linux, "git pull && ./install.sh"), "{linux:?}");
        assert!(has(&linux, "Copy"));
        assert!(has(&linux, "Run this in your asciiglow folder."));
        assert!(has(&linux, "All releases"));
        assert!(!has(&linux, "Release notes"), "{linux:?}");
        assert!(!has(&linux, "Open download page"));

        let windows = about_texts(Platform::Windows, &status);
        assert!(has(&windows, "Version 9.9.9 is out."), "{windows:?}");
        assert!(has(&windows, "Open download page"));
        assert!(!has(&windows, "git pull && ./install.sh"));
        assert!(!has(&windows, "Copy"));
    }

    /// Draws only the update section for the given Linux install kind.
    fn update_texts(install: LinuxInstall) -> Vec<String> {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 6000.0))),
            ..Default::default()
        };
        let mut actions = UiActions::default();
        let status = release();
        let mut out = ctx.run_ui(input, |ui| {
            update_section(ui, Platform::Linux, &status, None, install, &mut actions);
        });
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for s in out.shapes {
            collect(&s.shape, &mut texts);
        }
        texts
    }

    #[test]
    fn package_update_points_to_the_release_page() {
        let texts = update_texts(LinuxInstall::Package);
        let has = |s: &str| texts.iter().any(|t| t == s);
        assert!(has("Download the new .deb or .rpm from the release page."), "{texts:?}");
        assert!(has("Open release page"), "{texts:?}");
        assert!(!has("git pull && ./install.sh"), "{texts:?}");
        assert!(!has("Copy"), "{texts:?}");
        let source = update_texts(LinuxInstall::Source);
        assert!(source.iter().any(|t| t == "git pull && ./install.sh"), "{source:?}");
        assert!(!source.iter().any(|t| t == "Open release page"), "{source:?}");
        // Only one notes button here; the About tab's own button is "All releases".
        assert!(source.iter().any(|t| t == "Notes for this version"), "{source:?}");
        assert!(!source.iter().any(|t| t == "Release notes" || t == "All releases"), "{source:?}");
    }

    #[test]
    fn open_error_keeps_the_update_controls() {
        let has = |texts: &[String], s: &str| texts.iter().any(|t| t == s);
        let linux = about_texts_err(Platform::Linux, &release(), Some("x"));
        assert!(has(&linux, "Could not open the browser: x"), "{linux:?}");
        assert!(has(&linux, "git pull && ./install.sh"), "{linux:?}");
        assert!(has(&linux, "Copy"));
        let windows = about_texts_err(Platform::Windows, &release(), Some("x"));
        assert!(has(&windows, "Could not open the browser: x"), "{windows:?}");
        assert!(has(&windows, "Open download page"));
        let none = about_texts_err(Platform::Linux, &release(), None);
        assert!(!none.iter().any(|t| t.contains("Could not open")), "{none:?}");
    }

    #[test]
    fn update_failed_and_latest() {
        for platform in [Platform::Linux, Platform::Windows] {
            let failed = about_texts(platform, &UpdateStatus::Failed("curl was not found".into()));
            assert!(failed.iter().any(|t| t == "Could not check for updates: curl was not found"), "{failed:?}");
            let latest = about_texts(platform, &UpdateStatus::Latest);
            assert!(latest.iter().any(|t| t == "You have the latest version."), "{latest:?}");
        }
    }

    #[test]
    fn each_tab_shows_title_and_subtitle() {
        for tab in Tab::ALL {
            let mut c = Config::default();
            let (texts, _) = draw(&mut c, &Ok(vec![]), tab);
            assert!(texts.iter().any(|t| t == tab.title()), "{tab:?} {texts:?}");
            assert!(texts.iter().any(|t| t == tab.subtitle()), "{tab:?}");
        }
    }

    #[test]
    fn pages_only_show_their_own_settings() {
        let has = |tab, s: &str| {
            let mut c = Config::default();
            draw(&mut c, &Ok(vec![]), tab).0.iter().any(|t| t.contains(s))
        };
        assert!(has(Tab::Look, "Glow") && !has(Tab::Look, "Fade length"));
        assert!(has(Tab::Motion, "Fade length") && !has(Tab::Motion, "Zoom to fill"));
        assert!(has(Tab::Framing, "Edge fade") && !has(Tab::Framing, "Blank after"));
        assert!(has(Tab::Screensaver, "Blank after") && !has(Tab::Screensaver, "Browse..."));
        assert!(has(Tab::Advanced, "Cache size") && !has(Tab::Advanced, "Brightness threshold"));
    }

    #[test]
    fn explanations_mention_no_personal_setup() {
        for tab in Tab::ALL {
            let mut c = Config::default();
            for t in draw(&mut c, &Ok(vec![]), tab).0 {
                assert!(!t.contains("the OLED") && !t.contains("Off leaves those") && !t.contains("treatment"), "{t}");
            }
        }
    }

    #[test]
    fn apply_style_sets_sizes() {
        let ctx = egui::Context::default();
        apply_style(&ctx);
        let s = ctx.global_style();
        assert_eq!(s.text_styles[&egui::TextStyle::Body].size, 17.0);
        assert_eq!(s.text_styles[&egui::TextStyle::Small].size, 14.0);
        assert_eq!(s.text_styles[&egui::TextStyle::Heading].size, 28.0);
        assert_eq!(s.text_styles[&egui::TextStyle::Button].size, 17.0);
    }

    #[test]
    fn apply_style_forces_dark_even_when_system_is_light() {
        let ctx = egui::Context::default();
        apply_style(&ctx);
        let light = egui::RawInput { system_theme: Some(egui::Theme::Light), ..Default::default() };
        ctx.run_ui(light, |_| {}).textures_delta.clear();
        assert!(ctx.global_style().visuals.dark_mode);
    }
}
