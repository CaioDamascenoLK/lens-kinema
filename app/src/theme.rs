//! Lens Kinema's own look: a macOS-style toolbar (dark translucent bar, segmented control,
//! accent pill button). The two floors keep their engines' panels under it.

use egui::{Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

pub const BAR_HEIGHT: f32 = 46.0;
pub const BAR_BG: Color32 = Color32::from_rgb(0x26, 0x26, 0x29);
pub const BAR_EDGE: Color32 = Color32::from_rgb(0x0e, 0x0e, 0x10);
pub const SEGMENT_BG: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3c);
pub const SEGMENT_ON: Color32 = Color32::from_rgb(0x63, 0x63, 0x66);
pub const LABEL: Color32 = Color32::from_rgb(0xf5, 0xf5, 0xf7);
pub const LABEL_DIM: Color32 = Color32::from_rgb(0x98, 0x98, 0x9d);
pub const ACCENT: Color32 = Color32::from_rgb(0x0a, 0x84, 0xff);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x40, 0x9c, 0xff);
pub const DANGER: Color32 = Color32::from_rgb(0xff, 0x45, 0x3a);
pub const SUCCESS: Color32 = Color32::from_rgb(0x30, 0xd1, 0x58);

/// The Lens Kinema mark: a lens (two rings) with a play notch, drawn in `rect`.
pub fn logo(ui: &Ui, center: Pos2, radius: f32) {
    let p = ui.painter();
    p.circle_filled(center, radius, Color32::from_rgb(0x1c, 0x1c, 0x1e));
    p.circle_stroke(center, radius, Stroke::new(2.0, ACCENT));
    p.circle_stroke(center, radius * 0.55, Stroke::new(1.5, Color32::from_rgb(0x5e, 0x5c, 0xe6)));
    let r = radius * 0.32;
    let tri = vec![pos2(center.x - r * 0.6, center.y - r), pos2(center.x - r * 0.6, center.y + r), pos2(center.x + r, center.y)];
    p.add(egui::Shape::convex_polygon(tri, LABEL, Stroke::NONE));
}

/// A macOS segmented control. Returns the index clicked this frame, if any.
pub fn segmented(ui: &mut Ui, labels: &[&str], selected: usize, segment_width: f32) -> Option<usize> {
    let height = 26.0;
    let size = vec2(segment_width * labels.len() as f32 + 4.0, height);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect.expand(2.0));
    painter.rect_filled(rect, CornerRadius::same(8), SEGMENT_BG);
    let mut clicked = None;
    for (i, label) in labels.iter().enumerate() {
        let seg = Rect::from_min_size(pos2(rect.left() + 2.0 + segment_width * i as f32, rect.top() + 2.0), vec2(segment_width, height - 4.0));
        let response = ui.interact(seg, ui.scope_id().with(("kinema-segment", i)), Sense::click());
        if i == selected {
            painter.rect_filled(seg.translate(vec2(0.0, 0.5)), CornerRadius::same(6), Color32::from_black_alpha(70));
            painter.rect_filled(seg, CornerRadius::same(6), SEGMENT_ON);
        } else if response.hovered() {
            painter.rect_filled(seg, CornerRadius::same(6), Color32::from_white_alpha(10));
        }
        let color = if i == selected { LABEL } else { LABEL_DIM };
        painter.text(seg.center(), egui::Align2::CENTER_CENTER, *label, FontId::proportional(13.0), color);
        if response.clicked() && i != selected {
            clicked = Some(i);
        }
    }
    clicked
}

/// A rounded accent button (macOS "default button" look).
pub fn pill_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, LABEL);
    let size = galley.size() + Vec2::new(28.0, 10.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let fill = match (enabled, response.hovered()) {
        (false, _) => SEGMENT_BG,
        (true, true) => ACCENT_HOVER,
        (true, false) => ACCENT,
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(7), fill);
    painter.rect_stroke(rect, CornerRadius::same(7), Stroke::new(0.5, Color32::from_white_alpha(25)), StrokeKind::Inside);
    let text_color = if enabled { LABEL } else { LABEL_DIM };
    painter.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, text_color);
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// A small status dot + text, for the bridge's progress.
pub fn status_line(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 4.0, color);
        ui.label(egui::RichText::new(text).size(12.0).color(LABEL_DIM));
    });
}
