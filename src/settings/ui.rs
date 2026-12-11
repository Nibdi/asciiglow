//! The settings controls, each with a one-line explanation.

use super::outputs::toggle;
use crate::config::{Config, DEFAULT_RAMP};
use crate::files;
use crate::monitor::Monitor;
use crate::scene::SceneKind;
use crate::update::kind::InstallKind;
use crate::update::{self, UpdateStatus};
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
    /// How this copy was installed; found once at start (it runs dpkg or rpm).
    pub install: InstallKind,
    /// Why the browser could not be opened for the release page.
    pub open_error: Option<&'a str>,
    /// Bytes used by the video cache and by the log.
    pub sizes: (u64, u64),
    /// Why clearing or opening the cache or log failed.
    pub file_error: Option<&'a str>,
    /// The edited settings differ from the saved ones.
    pub dirty: bool,
}

/// The answer to "Do you want to upgrade?".
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ConfirmChoice {
    SaveAndUpdate,
    UpdateWithoutSaving,
    Update,
    Cancel,
}

/// Buttons pressed this frame.
#[derive(Default)]
pub struct UiActions {
    pub test: bool,
    pub open_windows_settings: bool,
    pub browse_folder: bool,
    pub check_updates: bool,
    /// The Update button: ask for confirmation.
    pub start_update: bool,
    pub confirm_update: Option<ConfirmChoice>,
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
    // While an update downloads or installs the settings are locked: the app exits when
    // it is done, so a change made meanwhile would be lost without a word. About stays
    // live to show the progress.
    let locked = info.update.is_updating() && tab != Tab::About;
    ui.add_enabled_ui(!locked, |ui| match tab {
        Tab::Look => {
            look(ui, c);
            UiActions::default()
        }
        Tab::Motion => {
            motion(ui, c);
            UiActions::default()
        }
        Tab::Framing => {
            framing(ui, c);
            UiActions::default()
        }
        Tab::Screensaver => screensaver(ui, c, monitors, platform),
        Tab::Advanced => advanced(ui, c, info),
        Tab::About => about(ui, platform, info),
    })
    .inner
}

/// The Save, Revert and Reset buttons of the footer: "save", "revert" or "reset" when one
/// is pressed. `locked` (an update is running) disables all three.
pub fn footer_buttons(ui: &mut Ui, save_label: &str, locked: bool) -> Option<&'static str> {
    ui.add_enabled_ui(!locked, |ui| {
        let mut action = None;
        if ui.add(egui::Button::new(save_label).fill(ACCENT)).clicked() {
            action = Some("save");
        }
        if ui.button("Revert").clicked() {
            action = Some("revert");
        }
        if ui.button("Reset to defaults").clicked() {
            action = Some("reset");
        }
        action
    })
    .inner
}

/// Colour styles as stored in the config, with the names Settings shows.
pub const COLOUR_STYLES: [(&str, &str); 5] = [
    ("clip", "Clip colours"),
    ("green", "Green terminal"),
    ("amber", "Amber CRT"),
    ("white", "Plain white"),
    ("custom", "Your own colour"),
];

/// The name of a colour style; anything unknown plays as clip colours.
pub fn colour_name(style: &str) -> &'static str {
    COLOUR_STYLES.iter().find(|(id, _)| *id == style).map_or(COLOUR_STYLES[0].1, |(_, name)| name)
}

/// The style after the "Your own colour" widgets ran: any change to the colour
/// selects it. Compares values, so it works whichever widget made the change.
pub fn style_after_own_colour(style: &str, before: [u8; 3], after: [u8; 3]) -> String {
    if before != after { "custom".to_string() } else { style.to_string() }
}

pub fn hex_of([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// `#1B22E0` or `1b22e0`; None for anything else.
pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let t = text.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    if t.len() != 6 || !t.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

pub fn colour_popup_id() -> egui::Id {
    egui::Id::unique("colour_popup")
}

pub fn show_popup_id() -> egui::Id {
    egui::Id::unique("show_popup")
}

/// The colours a style's swatch shows: three stripes for the clip's own colours.
fn swatch_colours(style: &str, custom: [u8; 3]) -> Vec<egui::Color32> {
    match crate::colour::base(style, custom) {
        Some(rgb) => {
            let [r, g, b] = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
            vec![egui::Color32::from_rgb(r, g, b)]
        }
        None => vec![egui::Color32::from_rgb(230, 80, 90), egui::Color32::from_rgb(90, 200, 120), egui::Color32::from_rgb(80, 140, 240)],
    }
}

const SWATCH: f32 = 16.0;

fn paint_swatch(painter: &egui::Painter, rect: egui::Rect, colours: &[egui::Color32]) {
    let w = rect.width() / colours.len() as f32;
    for (i, c) in colours.iter().enumerate() {
        let x = rect.left() + w * i as f32;
        painter.rect_filled(egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + w, rect.bottom())), 0.0, *c);
    }
    painter.rect_stroke(rect, 2.0, egui::Stroke::new(1.0, egui::Color32::from_gray(90)), egui::StrokeKind::Inside);
}

/// A button with an optional swatch, `text` and a small down arrow. The arrow
/// is painted, so it never depends on a font having an arrow glyph.
fn dropdown_button(ui: &mut Ui, swatch: Option<&[egui::Color32]>, text: &str, open: bool) -> egui::Response {
    let pad = ui.spacing().button_padding;
    let galley = egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Button);
    let swatch_w = if swatch.is_some() { SWATCH + 8.0 } else { 0.0 };
    let arrow_w = 10.0;
    let size = egui::vec2(
        pad.x * 2.0 + swatch_w + galley.size().x + 10.0 + arrow_w,
        (galley.size().y + pad.y * 2.0).max(ui.spacing().interact_size.y),
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let v = if open { ui.visuals().widgets.open } else { *ui.style().interact(&response) };
        let painter = ui.painter();
        painter.rect(rect.expand(v.expansion), v.corner_radius, v.weak_bg_fill, v.bg_stroke, egui::StrokeKind::Inside);
        let mut x = rect.left() + pad.x;
        if let Some(colours) = swatch {
            paint_swatch(painter, egui::Rect::from_min_size(egui::pos2(x, rect.center().y - SWATCH / 2.0), egui::vec2(SWATCH, SWATCH)), colours);
            x += swatch_w;
        }
        painter.galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley, v.text_color());
        let c = egui::pos2(rect.right() - pad.x - arrow_w / 2.0, rect.center().y);
        let h = arrow_w / 2.0;
        let points = vec![egui::pos2(c.x - h, c.y - h * 0.5), egui::pos2(c.x + h, c.y - h * 0.5), egui::pos2(c.x, c.y + h * 0.6)];
        painter.add(egui::Shape::convex_polygon(points, v.fg_stroke.color, egui::Stroke::NONE));
    }
    response
}

fn popup_heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().strong());
}

/// The Colour row: one button with the current style, opening the presets and
/// the picker for your own colour.
fn colour_picker(ui: &mut Ui, c: &mut Config) {
    let id = colour_popup_id();
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    let response = dropdown_button(ui, Some(&swatch_colours(&c.colour_style, c.custom_colour)), colour_name(&c.colour_style), open);
    egui::Popup::menu(&response)
        .id(id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(300.0);
            popup_heading(ui, "Presets");
            for (style, name) in COLOUR_STYLES {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(SWATCH, SWATCH), egui::Sense::hover());
                    paint_swatch(ui.painter(), rect, &swatch_colours(style, c.custom_colour));
                    if ui.selectable_label(c.colour_style == style, name).clicked() {
                        c.colour_style = style.to_string();
                    }
                });
            }
            ui.separator();
            popup_heading(ui, "Your own colour");
            let before = c.custom_colour;
            colour_square(ui, &mut c.custom_colour);
            colour_values(ui, &mut c.custom_colour);
            c.colour_style = style_after_own_colour(&c.colour_style, before, c.custom_colour);
        });
}

/// A saturation/value square and a hue bar for `rgb`.
fn colour_square(ui: &mut Ui, rgb: &mut [u8; 3]) {
    use egui::ecolor::HsvaGamma;
    let mem = egui::Id::unique("own_colour_hsv");
    let as_rgb = |h: HsvaGamma| {
        let c = egui::Color32::from(h);
        [c.r(), c.g(), c.b()]
    };
    // Keep the hue while the colour is grey or black, where rgb has none.
    let mut hsv = ui
        .data(|d| d.get_temp::<HsvaGamma>(mem))
        .filter(|h| as_rgb(*h) == *rgb)
        .unwrap_or_else(|| HsvaGamma::from(egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2])));
    let start = hsv;
    let width = 300.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 150.0), egui::Sense::click_and_drag());
    if let Some(p) = response.interact_pointer_pos() {
        hsv.s = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        hsv.v = 1.0 - ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
    }
    let h = hsv.h;
    gradient(ui, rect, 24, 24, |x, y| HsvaGamma { h, s: x, v: 1.0 - y, a: 1.0 }.into());
    let dot = egui::pos2(rect.left() + hsv.s * rect.width(), rect.top() + (1.0 - hsv.v) * rect.height());
    ui.painter().circle_stroke(dot, 6.0, egui::Stroke::new(2.0, egui::Color32::WHITE));
    let (bar, response) = ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::click_and_drag());
    if let Some(p) = response.interact_pointer_pos() {
        hsv.h = ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
    }
    gradient(ui, bar, 36, 1, |x, _| HsvaGamma { h: x, s: 1.0, v: 1.0, a: 1.0 }.into());
    let x = bar.left() + hsv.h * bar.width();
    ui.painter().rect_stroke(
        egui::Rect::from_center_size(egui::pos2(x, bar.center().y), egui::vec2(6.0, bar.height() + 4.0)),
        2.0,
        egui::Stroke::new(2.0, egui::Color32::WHITE),
        egui::StrokeKind::Outside,
    );
    // Only a drag or click here writes: the colour is never rewritten by
    // the trip through hue, saturation and value alone.
    if hsv != start {
        *rgb = as_rgb(hsv);
    }
    ui.data_mut(|d| d.insert_temp(mem, hsv));
}

/// Fill `rect` with a mesh whose colour at (x, y), each 0..1, is `colour_at`.
fn gradient(ui: &Ui, rect: egui::Rect, nx: u32, ny: u32, colour_at: impl Fn(f32, f32) -> egui::Color32) {
    let mut mesh = egui::Mesh::default();
    for yi in 0..=ny {
        for xi in 0..=nx {
            let (fx, fy) = (xi as f32 / nx as f32, yi as f32 / ny as f32);
            mesh.colored_vertex(egui::pos2(rect.left() + fx * rect.width(), rect.top() + fy * rect.height()), colour_at(fx, fy));
        }
    }
    for yi in 0..ny {
        for xi in 0..nx {
            let i = yi * (nx + 1) + xi;
            mesh.add_triangle(i, i + 1, i + nx + 1);
            mesh.add_triangle(i + 1, i + nx + 2, i + nx + 1);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// `R 27 | G 34 | B 224 | #1B22E0`, all editable.
fn colour_values(ui: &mut Ui, rgb: &mut [u8; 3]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        for (i, prefix) in ["R ", "G ", "B "].into_iter().enumerate() {
            ui.add(egui::DragValue::new(&mut rgb[i]).prefix(prefix).range(0..=255).speed(0.5));
            ui.label(RichText::new("|").weak());
        }
        let edit_id = egui::Id::unique("own_colour_hex");
        let mem = edit_id.with("text");
        // While typing, keep the half-typed text; otherwise follow the colour.
        let mut text = if ui.memory(|m| m.has_focus(edit_id)) {
            ui.data(|d| d.get_temp::<String>(mem)).unwrap_or_else(|| hex_of(*rgb))
        } else {
            hex_of(*rgb)
        };
        if ui.add(egui::TextEdit::singleline(&mut text).id(edit_id).desired_width(80.0)).changed()
            && let Some(v) = parse_hex(&text)
        {
            *rgb = v;
        }
        ui.data_mut(|d| d.insert_temp(mem, text));
    });
}

/// The preview's "Show" choice: example clips, then built-in scenes. `current`
/// and the result are EXAMPLES indexes, or past them SceneKind::ALL indexes.
/// `ok`: which example clips could be written. Returns a new choice.
pub fn show_picker(ui: &mut Ui, current: usize, ok: &[bool]) -> Option<usize> {
    let clips = crate::example::EXAMPLES.len();
    let name = match current.checked_sub(clips) {
        None => crate::example::EXAMPLES.get(current).map_or("", |ex| ex.name),
        Some(j) => SceneKind::ALL.get(j).map_or("", |k| k.label()),
    };
    let mut pick = None;
    ui.label("Show");
    let id = show_popup_id();
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    let response = dropdown_button(ui, None, name, open);
    egui::Popup::menu(&response).id(id).show(|ui| {
        ui.set_min_width(180.0);
        popup_heading(ui, "Example clips");
        for (i, ex) in crate::example::EXAMPLES.iter().enumerate() {
            let enabled = ok.get(i).copied().unwrap_or(false);
            if ui.add_enabled(enabled, egui::Button::selectable(current == i, ex.name)).clicked() {
                pick = Some(i);
            }
        }
        ui.separator();
        popup_heading(ui, "Built-in scenes");
        for (j, kind) in SceneKind::ALL.iter().enumerate() {
            if ui.add(egui::Button::selectable(current == clips + j, kind.label())).clicked() {
                pick = Some(clips + j);
            }
        }
    });
    pick.filter(|&i| i != current)
}

fn look(ui: &mut Ui, c: &mut Config) {
    ui.horizontal(|ui| {
        ui.label("Colour");
        colour_picker(ui, c);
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
    update_section(ui, platform, info.update, info.open_error, info.install, info.dirty, &mut actions);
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
    if let (Some(e), false) = (info.open_error, matches!(info.update, UpdateStatus::Available(_) | UpdateStatus::NotReady(_) | UpdateStatus::Confirm(_) | UpdateStatus::UpdateFailed(..))) {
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

fn update_section(ui: &mut Ui, platform: Platform, status: &UpdateStatus, open_error: Option<&str>, install: InstallKind, dirty: bool, actions: &mut UiActions) {
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.label(format!("Version {}", update::CURRENT));
        let idle = !matches!(status, UpdateStatus::Checking) && !status.is_busy();
        actions.check_updates = ui.add_enabled(idle, egui::Button::new("Check for updates")).clicked();
    });
    match status {
        UpdateStatus::Idle => {}
        UpdateStatus::Checking => help(ui, "Checking..."),
        UpdateStatus::Latest => help(ui, "You have the latest version."),
        UpdateStatus::Failed(reason) => help(ui, &format!("Could not check for updates: {reason}")),
        UpdateStatus::Available(release) => {
            ui.label(format!("Version {} is out.", release.version));
            let self_updating = matches!(install, InstallKind::Windows | InstallKind::Deb | InstallKind::Rpm);
            match platform {
                _ if self_updating => {
                    actions.start_update = ui.button("Update").clicked();
                }
                Platform::Windows => {
                    if ui.button("Open download page").clicked() {
                        actions.open_release = Some(release.url.clone());
                    }
                }
                Platform::Linux => match install {
                    InstallKind::Deb | InstallKind::Rpm | InstallKind::Other | InstallKind::Windows => {
                        help(ui, "Download the new .deb or .rpm from the release page.");
                        if ui.button("Open release page").clicked() {
                            actions.open_release = Some(release.url.clone());
                        }
                    }
                    InstallKind::LinuxSource => {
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
        UpdateStatus::Confirm(release) => {
            ui.label(format!("Do you want to upgrade to version {}?", release.version));
            if dirty {
                help(ui, "You have unsaved changes.");
            }
            ui.horizontal_wrapped(|ui| {
                if dirty {
                    if ui.button("Save and update").clicked() {
                        actions.confirm_update = Some(ConfirmChoice::SaveAndUpdate);
                    }
                    if ui.button("Update without saving").clicked() {
                        actions.confirm_update = Some(ConfirmChoice::UpdateWithoutSaving);
                    }
                    if ui.button("Cancel").clicked() {
                        actions.confirm_update = Some(ConfirmChoice::Cancel);
                    }
                } else {
                    if ui.button("Yes").clicked() {
                        actions.confirm_update = Some(ConfirmChoice::Update);
                    }
                    if ui.button("No").clicked() {
                        actions.confirm_update = Some(ConfirmChoice::Cancel);
                    }
                }
                if ui.button("Release notes").clicked() {
                    actions.open_release = Some(release.url.clone());
                }
            });
            if let Some(e) = open_error {
                help(ui, &format!("Could not open the browser: {e}"));
            }
        }
        UpdateStatus::Downloading(_) => help(ui, "Downloading..."),
        UpdateStatus::Installing(_) => help(ui, "Installing..."),
        UpdateStatus::UpdateFailed(release, reason) => {
            help(ui, &update::failure_text(reason));
            if ui.button("Open release page").clicked() {
                actions.open_release = Some(release.url.clone());
            }
            if let Some(e) = open_error {
                help(ui, &format!("Could not open the browser: {e}"));
            }
        }
        UpdateStatus::NotReady(release) => {
            ui.label(format!("Version {} is out, the download for this system is not ready yet.", release.version));
            if ui.button("Open release page").clicked() {
                actions.open_release = Some(release.url.clone());
            }
            if let Some(e) = open_error {
                help(ui, &format!("Could not open the browser: {e}"));
            }
        }
    }
}

const START_HELP: &str = "Minutes without mouse or keyboard input before the screensaver starts. Playing videos and games hold it off.";

fn screensaver(ui: &mut Ui, c: &mut Config, monitors: &Result<Vec<Monitor>, String>, platform: Platform) -> UiActions {
    let mut actions = UiActions::default();
    let start_help = match platform {
        Platform::Linux => START_HELP.to_string(),
        Platform::Windows => format!("{START_HELP} Saved into Windows' own screensaver settings."),
    };
    // Clamped only when the user drags or types, so a longer (or shorter) wait
    // set in Windows' own dialog shows as it is and is not cut on Save.
    row(ui, "Start after", &start_help, |ui| {
        ui.add(Slider::new(&mut c.idle_minutes, 1.0..=60.0).suffix(" min").clamping(egui::SliderClamping::Edits));
    });
    slider(ui, "Blank after", "After this many minutes the screensaver goes black, so the screens can turn off.", &mut c.saver_minutes, 5.0..=120.0, " min");
    #[cfg(target_os = "linux")]
    if platform == Platform::Linux && crate::screen_off::taken_over() {
        if crate::screen_off::omarchy_taken_over() {
            help(ui, crate::screen_off::OMARCHY_SETTINGS_NOTE);
        } else {
            help(ui, "ASCII Glow keeps your desktop's screen-off time in step with this. Removing ASCII Glow puts your old time back.");
        }
    }
    ui.checkbox(&mut c.lock_on_close, "Lock when the screensaver closes");
    match platform {
        Platform::Linux => help(ui, "Closing the screensaver then shows the lock screen and asks for your password."),
        Platform::Windows => {
            help(ui, "Closing the screensaver then shows the Windows sign-in screen.");
            actions.open_windows_settings = ui.button("Open Windows screensaver settings").clicked();
            help(ui, "Windows' own screensaver settings, if you need them.");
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
            let install = if platform == Platform::Windows { InstallKind::Windows } else { InstallKind::LinuxSource };
            let info = PageInfo { update, install, open_error, sizes: (217 * 1024 * 1024, 4096), file_error, dirty: false };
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
                    page(ui, tab, &mut c, &mons, Platform::Linux, &PageInfo { update: &UpdateStatus::Idle, install: InstallKind::Other, open_error: None, sizes: (0, 0), file_error: None, dirty: false });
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

    /// Draw `f` three times in a styled context with popup `open` opened in
    /// the first frame; return the texts of the last frame. Any glyph no font
    /// has panics (it would be drawn as an empty box).
    fn draw_ui(open: Option<egui::Id>, mut f: impl FnMut(&mut Ui)) -> Vec<String> {
        let ctx = egui::Context::default();
        apply_style(&ctx);
        ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Panic);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 3000.0))),
            ..Default::default()
        };
        // Opened inside a frame, as a click would; the next frame shows it laid out.
        ctx.run_ui(input.clone(), |ui| {
            if let Some(id) = open {
                egui::Popup::open_id(ui.ctx(), id);
            }
            f(ui)
        })
        .textures_delta
        .clear();
        ctx.run_ui(input.clone(), |ui| f(ui)).textures_delta.clear();
        let mut out = ctx.run_ui(input, |ui| f(ui));
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for s in out.shapes {
            collect(&s.shape, &mut texts);
        }
        texts
    }

    fn look_texts(c: &mut Config, open: bool) -> Vec<String> {
        let info = PageInfo { update: &UpdateStatus::Idle, install: InstallKind::Other, open_error: None, sizes: (0, 0), file_error: None, dirty: false };
        draw_ui(open.then(colour_popup_id), |ui| {
            page(ui, Tab::Look, c, &Ok(vec![]), Platform::Linux, &info);
        })
    }

    #[test]
    fn look_has_one_colour_picker() {
        let mut c = Config::default();
        let texts = look_texts(&mut c, false);
        let count = |s: &str| texts.iter().filter(|t| *t == s).count();
        assert_eq!(count("Colour"), 1, "{texts:?}");
        // The button shows the current style; the other choices wait in the popup.
        assert_eq!(count("Clip colours"), 1, "{texts:?}");
        for gone in ["Green terminal", "Amber CRT", "Plain white", "Pick colour", "Presets"] {
            assert_eq!(count(gone), 0, "{gone} in {texts:?}");
        }
        assert!(texts.iter().any(|t| t == "Draw every letter in the clip's own colours, or in one colour like an old terminal."));
        c.colour_style = "custom".into();
        let texts = look_texts(&mut c, false);
        assert!(texts.iter().any(|t| t == "Your own colour"), "{texts:?}");
    }

    #[test]
    fn colour_popup_has_presets_and_own_colour() {
        let mut c = Config { custom_colour: [27, 34, 224], ..Default::default() };
        let texts = look_texts(&mut c, true);
        let has = |s: &str| texts.iter().any(|t| t == s);
        for want in ["Presets", "Clip colours", "Green terminal", "Amber CRT", "Plain white"] {
            assert!(has(want), "missing {want:?} in {texts:?}");
        }
        // The values row, drawn left to right: R 27 | G 34 | B 224 | #1B22E0
        let row = ["R ", "27", "|", "G ", "34", "|", "B ", "224", "|", "#1B22E0"];
        assert!(texts.windows(row.len()).any(|w| w == row), "{texts:?}");
        // Once as the last preset row and once as the heading over the picker.
        assert_eq!(texts.iter().filter(|t| *t == "Your own colour").count(), 2, "{texts:?}");
        assert_eq!(texts.iter().filter(|t| *t == "|").count(), 3, "{texts:?}");
        // Opening it changes nothing.
        assert_eq!((c.colour_style.as_str(), c.custom_colour), ("clip", [27, 34, 224]));
    }

    #[test]
    fn opening_the_picker_never_changes_the_colour() {
        // A colour that does not survive the trip through hue/saturation/value
        // exactly must not be rewritten (that would also select "custom").
        let mut changed = Vec::new();
        for r in (0..=255u16).step_by(51) {
            for g in [0u8, 1, 128, 255] {
                let mut c = Config { custom_colour: [r as u8, g, 255 - r as u8], ..Default::default() };
                let was = c.custom_colour;
                look_texts(&mut c, true);
                if c.custom_colour != was || c.colour_style != "clip" {
                    changed.push((was, c.custom_colour));
                }
            }
        }
        assert!(changed.is_empty(), "{changed:?}");
    }

    #[test]
    fn colour_names() {
        assert_eq!(COLOUR_STYLES.map(|(_, name)| name), ["Clip colours", "Green terminal", "Amber CRT", "Plain white", "Your own colour"]);
        assert_eq!(COLOUR_STYLES.map(|(id, _)| id), ["clip", "green", "amber", "white", "custom"]);
        assert_eq!(colour_name("amber"), "Amber CRT");
        assert_eq!(colour_name("nonsense"), "Clip colours");
    }

    #[test]
    fn changing_own_colour_selects_it() {
        // The rule compares the colour before and after the widgets, never a
        // widget's changed flag (egui's colour button missed it: style stayed "clip").
        assert_eq!(style_after_own_colour("clip", [1, 2, 3], [1, 2, 3]), "clip");
        assert_eq!(style_after_own_colour("green", [1, 2, 3], [1, 2, 4]), "custom");
        assert_eq!(style_after_own_colour("custom", [1, 2, 3], [9, 2, 3]), "custom");
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(hex_of([27, 34, 224]), "#1B22E0");
        assert_eq!(parse_hex("#1B22E0"), Some([27, 34, 224]));
        assert_eq!(parse_hex(" 1b22e0 "), Some([27, 34, 224]));
        assert_eq!(parse_hex("#1B22E"), None);
        assert_eq!(parse_hex("#GGGGGG"), None);
    }

    fn show_texts(current: usize, open: bool) -> Vec<String> {
        let ok = [true; crate::example::EXAMPLES.len()];
        draw_ui(open.then(show_popup_id), |ui| {
            show_picker(ui, current, &ok);
        })
    }

    #[test]
    fn preview_show_is_one_dropdown() {
        let n = crate::example::EXAMPLES.len();
        let closed = show_texts(0, false);
        assert!(closed.iter().any(|t| t == "Show"), "{closed:?}");
        assert!(closed.iter().any(|t| t == "Flower"), "{closed:?}");
        for gone in ["Jellyfish", "Ink", "Plasma", "Fire", "Falling code", "Example clips"] {
            assert!(!closed.iter().any(|t| t == gone), "{gone} in {closed:?}");
        }
        assert!(show_texts(n + 2, false).iter().any(|t| t == "Falling code"));
        let open = show_texts(0, true);
        let pos = |s: &str| open.iter().position(|t| t == s).unwrap_or_else(|| panic!("missing {s} in {open:?}"));
        // Grouped: clips under their heading, then scenes under theirs.
        assert!(pos("Example clips") < pos("Jellyfish") && pos("Jellyfish") < pos("Ink"));
        assert!(pos("Ink") < pos("Built-in scenes") && pos("Built-in scenes") < pos("Plasma"));
        assert!(pos("Plasma") < pos("Fire") && pos("Fire") < pos("Falling code"));
    }

    #[test]
    fn screensaver_tab_has_no_missing_glyphs() {
        let mut c = Config::default();
        let info = PageInfo { update: &UpdateStatus::Idle, install: InstallKind::Other, open_error: None, sizes: (0, 0), file_error: None, dirty: false };
        for platform in [Platform::Linux, Platform::Windows] {
            draw_ui(None, |ui| {
                page(ui, Tab::Screensaver, &mut c, &Ok(vec![]), platform, &info);
            });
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
    fn windows_section_has_start_and_lock() {
        let mut c = Config::default();
        let (texts, _) = draw_on(&mut c, &Ok(vec![monitor("Display1", "Display1")]), Tab::Screensaver, Platform::Windows);
        let has = |s: &str| texts.iter().any(|t| t == s);
        assert!(has("Start after"), "{texts:?}");
        assert!(has("Minutes without mouse or keyboard input before the screensaver starts. Playing videos and games hold it off. Saved into Windows' own screensaver settings."), "{texts:?}");
        assert!(has("Lock when the screensaver closes"), "{texts:?}");
        assert!(has("Closing the screensaver then shows the Windows sign-in screen."), "{texts:?}");
        assert!(has("Blank after") && has("Test screensaver"));
        // The Linux texts are not shown on Windows.
        assert!(!has("Minutes without mouse or keyboard input before the screensaver starts. Playing videos and games hold it off."));
        assert!(!has("Closing the screensaver then shows the lock screen and asks for your password."));
    }

    #[test]
    fn windows_section_has_settings_button() {
        let mut c = Config::default();
        let (texts, _) = draw_on(&mut c, &Ok(vec![]), Tab::Screensaver, Platform::Windows);
        assert!(texts.iter().any(|t| t == "Open Windows screensaver settings"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Windows' own screensaver settings, if you need them."), "{texts:?}");
        assert!(!texts.iter().any(|t| t == "The wait time and lock are set in Windows' own screensaver settings."));
    }

    #[test]
    fn start_after_keeps_a_wait_outside_the_slider() {
        // Two hours set in Windows' own dialog must not be cut to 60 by drawing.
        let mut c = Config { idle_minutes: 120.0, ..Config::default() };
        draw_on(&mut c, &Ok(vec![]), Tab::Screensaver, Platform::Windows);
        assert_eq!(c.idle_minutes, 120.0);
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
        UpdateStatus::Available(Release { version: "9.9.9".into(), url: "u".into(), assets: vec![] })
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
        // An installed Windows copy updates itself.
        assert!(has(&windows, "Update"), "{windows:?}");
        assert!(!has(&windows, "Open download page"));
        // One that was only unpacked still goes to the download page.
        let unpacked = section(Platform::Windows, InstallKind::Other, &status, false, None).texts;
        assert!(has(&unpacked, "Open download page"), "{unpacked:?}");
        assert!(!has(&unpacked, "Update"), "{unpacked:?}");
        assert!(!has(&windows, "git pull && ./install.sh"));
        assert!(!has(&windows, "Copy"));
    }

    /// Draws only the update section for the given Linux install kind.
    fn update_texts(install: InstallKind) -> Vec<String> {
        update_texts_for(install, &release())
    }

    fn update_texts_for(install: InstallKind, status: &UpdateStatus) -> Vec<String> {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 6000.0))),
            ..Default::default()
        };
        let mut actions = UiActions::default();
        let mut out = ctx.run_ui(input, |ui| {
            update_section(ui, Platform::Linux, status, None, install, false, &mut actions);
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
        let kind = InstallKind::Other;
        let texts = update_texts(kind);
        let has = |s: &str| texts.iter().any(|t| t == s);
        assert!(has("Download the new .deb or .rpm from the release page."), "{kind:?} {texts:?}");
        assert!(has("Open release page"), "{kind:?} {texts:?}");
        assert!(!has("git pull && ./install.sh"), "{kind:?} {texts:?}");
        assert!(!has("Copy"), "{kind:?} {texts:?}");
        let source = update_texts(InstallKind::LinuxSource);
        assert!(source.iter().any(|t| t == "git pull && ./install.sh"), "{source:?}");
        assert!(!source.iter().any(|t| t == "Open release page"), "{source:?}");
        // Only one notes button here; the About tab's own button is "All releases".
        assert!(source.iter().any(|t| t == "Notes for this version"), "{source:?}");
        assert!(!source.iter().any(|t| t == "Release notes" || t == "All releases"), "{source:?}");
    }

    #[test]
    fn pressed_not_ready_message() {
        let status = UpdateStatus::NotReady(Release { version: "9.9.9".into(), url: "u".into(), assets: vec![] });
        let want = "Version 9.9.9 is out, the download for this system is not ready yet.";
        for platform in [Platform::Linux, Platform::Windows] {
            let texts = about_texts(platform, &status);
            assert!(texts.iter().any(|t| t == want), "{platform:?} {texts:?}");
            assert!(texts.iter().any(|t| t == "Open release page"), "{platform:?} {texts:?}");
            assert!(!texts.iter().any(|t| t == "Open download page" || t == "Copy" || t == "Version 9.9.9 is out."), "{texts:?}");
        }
        let deb = update_texts_for(InstallKind::Deb, &status);
        assert!(deb.iter().any(|t| t == want), "{deb:?}");
        // A failed browser open shows once, in the section.
        let err = about_texts_err(Platform::Linux, &status, Some("x"));
        assert_eq!(err.iter().filter(|t| t.as_str() == "Could not open the browser: x").count(), 1, "{err:?}");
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
        assert!(has(&windows, "Update"));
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

    /// What one drawing of the update section showed, and what a click on `click` did.
    struct Section {
        texts: Vec<String>,
        check: bool,
        start: bool,
        confirm: Option<ConfirmChoice>,
        open: Option<String>,
    }

    fn section(platform: Platform, install: InstallKind, status: &UpdateStatus, dirty: bool, click: Option<&str>) -> Section {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 6000.0));
        let mut out = Section { texts: Vec::new(), check: false, start: false, confirm: None, open: None };
        let frame = |events: Vec<egui::Event>, first: bool, out: &mut Section| -> Option<egui::Pos2> {
            let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let mut actions = UiActions::default();
            let mut full = ctx.run_ui(input, |ui| update_section(ui, platform, status, None, install, dirty, &mut actions));
            full.textures_delta.clear();
            let mut texts = Vec::new();
            let mut found = None;
            for s in &full.shapes {
                collect(&s.shape, &mut texts);
                if let (Some(label), egui::Shape::Text(t)) = (click, &s.shape) {
                    if t.galley.text() == label && found.is_none() {
                        found = Some(s.shape.visual_bounding_rect().center());
                    }
                }
            }
            if first {
                out.texts = texts;
            }
            out.check |= actions.check_updates;
            out.start |= actions.start_update;
            out.confirm = out.confirm.or(actions.confirm_update);
            out.open = out.open.take().or(actions.open_release);
            found
        };
        let pos = frame(vec![], true, &mut out);
        if let Some(pos) = pos {
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(vec![egui::Event::PointerMoved(pos)], false, &mut out);
            frame(vec![button(true)], false, &mut out);
            frame(vec![button(false)], false, &mut out);
        }
        out
    }

    fn rel() -> Release {
        Release { version: "9.9.9".into(), url: "u".into(), assets: vec![] }
    }

    /// Draws `f` and then presses the widget whose text is `label` with a real pointer click
    /// over four frames. Returns what `f` returned in each frame.
    fn click_label<R>(label: &str, mut f: impl FnMut(&mut Ui) -> R) -> Vec<R> {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 6000.0));
        let mut results = Vec::new();
        let mut frame = |events: Vec<egui::Event>, results: &mut Vec<R>| -> Option<egui::Pos2> {
            let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let mut full = ctx.run_ui(input, |ui| results.push(f(ui)));
            full.textures_delta.clear();
            full.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(s.shape.visual_bounding_rect().center()),
                _ => None,
            })
        };
        let pos = frame(vec![], &mut results).unwrap_or_else(|| panic!("no {label:?} on screen"));
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(vec![egui::Event::PointerMoved(pos)], &mut results);
        frame(vec![button(true)], &mut results);
        frame(vec![button(false)], &mut results);
        results
    }

    fn page_info(update: &UpdateStatus) -> PageInfo<'_> {
        PageInfo { update, install: InstallKind::Deb, open_error: None, sizes: (0, 0), file_error: None, dirty: false }
    }

    #[test]
    fn settings_cannot_change_while_an_update_runs() {
        let monitors = Ok(vec![]);
        let click = |status: &UpdateStatus, tab, label| {
            let mut c = Config::default();
            click_label(label, |ui| {
                page(ui, tab, &mut c, &monitors, Platform::Linux, &page_info(status));
            });
            c
        };
        let before = Config::default();
        // The same clicks change the settings when nothing runs, so the test can fail.
        for status in [UpdateStatus::Idle, UpdateStatus::Available(rel()), UpdateStatus::Confirm(rel())] {
            assert_ne!(click(&status, Tab::Look, "Braille dots").braille, before.braille, "{status:?}");
            assert_ne!(click(&status, Tab::Look, "Long (70)").ramp, before.ramp, "{status:?}");
        }
        for status in [UpdateStatus::Downloading(rel()), UpdateStatus::Installing(rel())] {
            assert_eq!(click(&status, Tab::Look, "Braille dots").braille, before.braille, "{status:?}");
            assert_eq!(click(&status, Tab::Look, "Long (70)").ramp, before.ramp, "{status:?}");
        }
    }

    #[test]
    fn about_stays_live_while_an_update_runs() {
        let status = UpdateStatus::Downloading(rel());
        let mut c = Config::default();
        let out = click_label("GitHub page", |ui| page(ui, Tab::About, &mut c, &Ok(vec![]), Platform::Linux, &page_info(&status)));
        assert!(out.iter().any(|a| a.open_release.as_deref() == Some(update::GITHUB_URL)));
        let (texts, _) = draw_update(&mut c, &Ok(vec![]), Tab::About, Platform::Linux, &status, None);
        assert!(texts.iter().any(|t| t == "Downloading..."), "{texts:?}");
    }

    #[test]
    fn footer_buttons_are_locked_while_an_update_runs() {
        for (label, want) in [("Save", "save"), ("Revert", "revert"), ("Reset to defaults", "reset")] {
            let free = click_label(label, |ui| footer_buttons(ui, "Save", false));
            assert!(free.contains(&Some(want)), "{label}");
            let locked = click_label(label, |ui| footer_buttons(ui, "Save", true));
            assert!(locked.iter().all(Option::is_none), "{label}");
        }
    }

    #[test]
    fn the_click_helper_presses_enabled_buttons() {
        let s = section(Platform::Linux, InstallKind::Windows, &UpdateStatus::Latest, false, Some("Check for updates"));
        assert!(s.check);
        let s = section(Platform::Linux, InstallKind::Windows, &UpdateStatus::Latest, false, None);
        assert!(!s.check);
    }

    #[test]
    fn update_button_only_for_installed_copies() {
        let has = |install, platform| section(platform, install, &UpdateStatus::Available(rel()), false, None).texts.iter().any(|t| t == "Update");
        assert!(has(InstallKind::Windows, Platform::Windows));
        assert!(has(InstallKind::Deb, Platform::Linux));
        assert!(has(InstallKind::Rpm, Platform::Linux));
        assert!(!has(InstallKind::LinuxSource, Platform::Linux));
        assert!(!has(InstallKind::Other, Platform::Linux));
        assert!(!has(InstallKind::Other, Platform::Windows));
        // Other states never offer it.
        let idle = section(Platform::Linux, InstallKind::Deb, &UpdateStatus::Idle, false, None);
        assert!(!idle.texts.iter().any(|t| t == "Update"));
        let s = section(Platform::Linux, InstallKind::Deb, &UpdateStatus::Available(rel()), false, Some("Update"));
        assert!(s.start);
        let texts = &s.texts;
        assert!(texts.iter().any(|t| t == "Version 9.9.9 is out."), "{texts:?}");
    }

    #[test]
    fn confirm_text_and_buttons() {
        let status = UpdateStatus::Confirm(rel());
        let s = section(Platform::Linux, InstallKind::Deb, &status, false, None);
        for want in ["Do you want to upgrade to version 9.9.9?", "Yes", "No", "Release notes"] {
            assert!(s.texts.iter().any(|t| t == want), "missing {want:?} in {:?}", s.texts);
        }
        assert!(!s.texts.iter().any(|t| t == "Save and update" || t == "Update without saving"), "{:?}", s.texts);
        let click = |label| section(Platform::Linux, InstallKind::Deb, &status, false, Some(label));
        assert_eq!(click("Yes").confirm, Some(ConfirmChoice::Update));
        assert_eq!(click("No").confirm, Some(ConfirmChoice::Cancel));
        assert_eq!(click("Release notes").open.as_deref(), Some("u"));
        assert_eq!(click("Release notes").confirm, None);
    }

    #[test]
    fn confirm_with_unsaved_changes() {
        let status = UpdateStatus::Confirm(rel());
        let s = section(Platform::Linux, InstallKind::Deb, &status, true, None);
        for want in ["Do you want to upgrade to version 9.9.9?", "Save and update", "Update without saving", "Cancel", "Release notes"] {
            assert!(s.texts.iter().any(|t| t == want), "missing {want:?} in {:?}", s.texts);
        }
        assert!(!s.texts.iter().any(|t| t == "Yes" || t == "No"), "{:?}", s.texts);
        let click = |label| section(Platform::Linux, InstallKind::Deb, &status, true, Some(label));
        assert_eq!(click("Save and update").confirm, Some(ConfirmChoice::SaveAndUpdate));
        assert_eq!(click("Update without saving").confirm, Some(ConfirmChoice::UpdateWithoutSaving));
        assert_eq!(click("Cancel").confirm, Some(ConfirmChoice::Cancel));
    }

    #[test]
    fn update_button_ignored_while_busy() {
        for status in [UpdateStatus::Downloading(rel()), UpdateStatus::Installing(rel()), UpdateStatus::Confirm(rel())] {
            for label in ["Update", "Check for updates"] {
                let s = section(Platform::Linux, InstallKind::Deb, &status, false, Some(label));
                assert!(!s.start && !s.check && s.confirm.is_none(), "{status:?} {label}");
            }
            // The check button is drawn but disabled.
            let s = section(Platform::Linux, InstallKind::Deb, &status, false, None);
            assert!(s.texts.iter().any(|t| t == "Check for updates"));
            assert!(!s.texts.iter().any(|t| t == "Update"), "{:?}", s.texts);
        }
    }

    #[test]
    fn progress_texts() {
        let texts = |status| section(Platform::Linux, InstallKind::Deb, &status, false, None).texts;
        assert!(texts(UpdateStatus::Downloading(rel())).iter().any(|t| t == "Downloading..."));
        assert!(texts(UpdateStatus::Installing(rel())).iter().any(|t| t == "Installing..."));
        let failed = texts(UpdateStatus::UpdateFailed(rel(), "x".into()));
        assert!(failed.iter().any(|t| t == "Could not update: x"), "{failed:?}");
        assert!(failed.iter().any(|t| t == "Open release page"), "{failed:?}");
        let s = section(Platform::Linux, InstallKind::Deb, &UpdateStatus::UpdateFailed(rel(), "x".into()), false, Some("Open release page"));
        assert_eq!(s.open.as_deref(), Some("u"));
        // An install that worked but could not reopen Settings is not shown as a failure.
        let text = update::installed_not_reopened("9.9.9");
        let done = texts(UpdateStatus::UpdateFailed(rel(), text.clone()));
        assert!(done.iter().any(|t| t == "Updated to version 9.9.9. Close and reopen Settings."), "{done:?}");
        assert!(!done.iter().any(|t| t.contains("Could not update")), "{done:?}");
        // After a failure the check button works again.
        let s = section(Platform::Linux, InstallKind::Deb, &UpdateStatus::UpdateFailed(rel(), "x".into()), false, Some("Check for updates"));
        assert!(s.check);
    }
}
