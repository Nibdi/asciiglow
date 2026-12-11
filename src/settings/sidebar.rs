//! Left sidebar of the settings window: brand row and one row per tab.

use super::ui::{Tab, ACCENT};
use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Painter, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui};

const ROW_HEIGHT: f32 = 50.0;
const ICON_SIZE: f32 = 24.0;
const PAD_LEFT: f32 = 14.0;
const GAP: f32 = 14.0;
const DOT_RADIUS: f32 = 4.0;
const DOT_GAP: f32 = 8.0;
const MUTED: Color32 = Color32::from_rgb(0xb5, 0xb5, 0xb5);
const HOVER_FILL: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
const SELECTED_FILL: Color32 = Color32::from_rgb(0x2a, 0x12, 0x18);

/// The brand row and one clickable row per tab. A click sets `current`.
/// With `dot`, a small accent dot after "About" says an update is ready.
pub fn sidebar(ui: &mut Ui, current: &mut Tab, dot: bool) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new("A").font(FontId::monospace(22.0)).color(ACCENT));
        ui.label(RichText::new("ASCII Glow").size(17.0).strong().color(Color32::WHITE));
    });
    ui.add_space(22.0);
    for tab in Tab::ALL {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
        let selected = *current == tab;
        let p = ui.painter();
        if selected {
            p.rect_filled(rect, 8.0, SELECTED_FILL);
            let bar = Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height()));
            p.rect_filled(bar, CornerRadius { nw: 8, sw: 8, ne: 0, se: 0 }, ACCENT);
        } else if response.hovered() {
            p.rect_filled(rect, 8.0, HOVER_FILL);
        }
        let (icon_color, text_color) = if selected { (ACCENT, Color32::WHITE) } else { (MUTED, MUTED) };
        let icon_rect = Rect::from_min_size(
            Pos2::new(rect.min.x + PAD_LEFT, rect.center().y - ICON_SIZE / 2.0),
            egui::vec2(ICON_SIZE, ICON_SIZE),
        );
        icon(p, icon_rect, tab, icon_color);
        let text_rect = p.text(
            Pos2::new(icon_rect.max.x + GAP, rect.center().y),
            Align2::LEFT_CENTER,
            tab.title(),
            FontId::proportional(19.0),
            text_color,
        );
        if dot && tab == Tab::About {
            p.circle_filled(Pos2::new(text_rect.max.x + DOT_GAP + DOT_RADIUS, rect.center().y), DOT_RADIUS, ACCENT);
        }
        if response.has_focus() {
            p.rect_stroke(rect, 8.0, ui.visuals().selection.stroke, StrokeKind::Inside);
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, tab.title()));
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if response.clicked() {
            *current = tab;
        }
    }
}

/// Draw a tab's line icon inside `r`, scaled from a 24 unit grid.
fn icon(p: &Painter, r: Rect, tab: Tab, color: Color32) {
    let stroke = Stroke::new(1.8, color);
    let k = r.width() / 24.0;
    let pt = |x: f32, y: f32| Pos2::new(r.min.x + x * k, r.min.y + y * k);
    let seg = |a: (f32, f32), b: (f32, f32)| p.line_segment([pt(a.0, a.1), pt(b.0, b.1)], stroke);
    let poly = |pts: &[(f32, f32)]| p.add(egui::Shape::line(pts.iter().map(|&(x, y)| pt(x, y)).collect(), stroke));
    match tab {
        Tab::Look => {
            p.circle_stroke(pt(12.0, 12.0), 3.0 * k, stroke);
            for (a, b) in [
                ((12.0, 3.0), (12.0, 6.0)),
                ((12.0, 18.0), (12.0, 21.0)),
                ((3.0, 12.0), (6.0, 12.0)),
                ((18.0, 12.0), (21.0, 12.0)),
                ((5.6, 5.6), (7.7, 7.7)),
                ((16.3, 16.3), (18.4, 18.4)),
                ((5.6, 18.4), (7.7, 16.3)),
                ((16.3, 7.7), (18.4, 5.6)),
            ] {
                seg(a, b);
            }
        }
        Tab::Motion => {
            for y in [9.0, 15.0] {
                // M3 y c3-4 6 4 9 0 s6 4 9 0: two cubic segments forming one wave.
                let mut pts = Vec::new();
                for (x0, c1, c2, x1) in [(3.0, 6.0, 9.0, 12.0), (12.0, 15.0, 18.0, 21.0)] {
                    for i in 0..=16 {
                        let t = i as f32 / 16.0;
                        let u = 1.0 - t;
                        let bx = u * u * u * x0 + 3.0 * u * u * t * c1 + 3.0 * u * t * t * c2 + t * t * t * x1;
                        let by = u * u * u * y + 3.0 * u * u * t * (y - 4.0) + 3.0 * u * t * t * (y + 4.0) + t * t * t * y;
                        pts.push((bx, by));
                    }
                }
                poly(&pts);
            }
        }
        Tab::Framing => {
            poly(&[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)]);
            poly(&[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)]);
            poly(&[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)]);
            poly(&[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)]);
        }
        Tab::Screensaver => {
            p.rect_stroke(Rect::from_min_max(pt(3.0, 4.0), pt(21.0, 16.0)), 1.5 * k, stroke, StrokeKind::Middle);
            seg((8.0, 20.0), (16.0, 20.0));
            seg((12.0, 16.0), (12.0, 20.0));
        }
        Tab::Advanced => {
            // A cog: outer ring, eight rectangular teeth, small hub.
            p.circle_stroke(pt(12.0, 12.0), 7.0 * k, stroke);
            p.circle_stroke(pt(12.0, 12.0), 3.0 * k, stroke);
            for i in 0..8 {
                let (sin, cos) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                // Tooth corners as (radial, tangential) offsets from the centre.
                let corner = |r: f32, t: f32| (12.0 + r * cos - t * sin, 12.0 + r * sin + t * cos);
                poly(&[corner(7.0, -1.5), corner(9.5, -1.5), corner(9.5, 1.5), corner(7.0, 1.5), corner(7.0, -1.5)]);
            }
        }
        Tab::About => {
            // An "i" in a circle.
            p.circle_stroke(pt(12.0, 12.0), 9.0 * k, stroke);
            seg((12.0, 11.0), (12.0, 17.0));
            p.circle_filled(pt(12.0, 7.5), 1.2 * k, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run one frame of the sidebar; return the drawn text with its screen rect.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, current: &mut Tab) -> Vec<(String, Rect)> {
        frame_dot(ctx, events, current, false).0
    }

    /// Like `frame`, also returning every filled circle as (centre, radius, fill).
    fn frame_dot(ctx: &egui::Context, events: Vec<egui::Event>, current: &mut Tab, dot: bool) -> (Vec<(String, Rect)>, Vec<(Pos2, f32, Color32)>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(220.0, 600.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            sidebar(ui, current, dot);
        });
        out.textures_delta.clear();
        let mut texts = Vec::new();
        let mut circles = Vec::new();
        for s in out.shapes {
            collect(&s.shape, &mut texts, &mut circles);
        }
        (texts, circles)
    }

    fn collect(shape: &egui::Shape, out: &mut Vec<(String, Rect)>, circles: &mut Vec<(Pos2, f32, Color32)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            egui::Shape::Circle(c) if c.fill != Color32::TRANSPARENT => circles.push((c.center, c.radius, c.fill)),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out, circles)),
            _ => {}
        }
    }

    #[test]
    fn about_dot_shown_when_available() {
        let ctx = egui::Context::default();
        let mut tab = Tab::Look;
        let (_, plain) = frame_dot(&ctx, vec![], &mut tab, false);
        assert!(!plain.iter().any(|c| c.1 == 4.0), "{plain:?}");

        let (texts, dotted) = frame_dot(&ctx, vec![], &mut tab, true);
        let about = texts.iter().find(|t| t.0 == "About").unwrap().1;
        let dots: Vec<_> = dotted.iter().filter(|c| c.1 == 4.0 && c.2 == ACCENT).collect();
        assert_eq!(dots.len(), 1, "{dotted:?}");
        // Right of the word, on its line.
        assert!(dots[0].0.x > about.max.x, "{:?} vs {about:?}", dots[0].0);
        assert!((dots[0].0.y - about.center().y).abs() < 2.0, "{:?} vs {about:?}", dots[0].0);
    }

    #[test]
    fn draws_brand_and_all_tabs() {
        let ctx = egui::Context::default();
        let mut tab = Tab::default();
        let texts: Vec<String> = frame(&ctx, vec![], &mut tab).into_iter().map(|t| t.0).collect();
        assert!(texts.iter().any(|t| t == "ASCII Glow"), "{texts:?}");
        for t in Tab::ALL {
            assert!(texts.iter().any(|x| x == t.title()), "missing {}: {texts:?}", t.title());
        }
    }

    #[test]
    fn click_switches_tab() {
        let ctx = egui::Context::default();
        let mut tab = Tab::Look;
        let texts = frame(&ctx, vec![], &mut tab);
        let p = texts.iter().find(|t| t.0 == "Framing").unwrap().1.center();
        frame(&ctx, vec![egui::Event::PointerMoved(p)], &mut tab);
        let button = |pressed| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&ctx, vec![button(true)], &mut tab);
        frame(&ctx, vec![button(false)], &mut tab);
        assert_eq!(tab, Tab::Framing);
    }

    #[test]
    fn keyboard_focus_and_enter_switch_tab() {
        let ctx = egui::Context::default();
        let mut tab = Tab::Look;
        frame(&ctx, vec![], &mut tab);
        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        // Tab moves focus Look -> Motion -> Framing.
        for _ in 0..3 {
            frame(&ctx, vec![key(egui::Key::Tab, true)], &mut tab);
            frame(&ctx, vec![key(egui::Key::Tab, false)], &mut tab);
        }
        assert_eq!(tab, Tab::Look);
        frame(&ctx, vec![key(egui::Key::Enter, true)], &mut tab);
        frame(&ctx, vec![key(egui::Key::Enter, false)], &mut tab);
        assert_eq!(tab, Tab::Framing);
    }
}
