//! Lens Kinema's own look: a macOS-style toolbar (dark translucent bar, segmented control,
//! accent pill button). The two floors keep their engines' panels under it.

use egui::{Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

pub const BAR_HEIGHT: f32 = 46.0;
pub const BAR_BG: Color32 = Color32::from_rgb(0x26, 0x26, 0x29);
pub const BAR_EDGE: Color32 = Color32::from_rgb(0x0e, 0x0e, 0x10);
pub const SEGMENT_BG: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3c);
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

pub const LENS_PURPLE: Color32 = Color32::from_rgb(0x5e, 0x5c, 0xe6);

/// One segment of a [`segmented`] control.
pub struct Segment<'a> {
    pub label: &'a str,
    /// The fill when this segment is the selected one (the lens blue or purple).
    pub tint: Color32,
    /// Extra room before this segment: a gap that splits the control into groups.
    pub gap_before: f32,
    pub tooltip: &'a str,
}

/// The width a [`segmented`] control needs.
pub fn segmented_width(ui: &Ui, segments: &[Segment<'_>]) -> f32 {
    segments.iter().map(|s| segment_width(ui, s.label) + s.gap_before).sum::<f32>() + 4.0 * group_count(segments) as f32
}

fn group_count(segments: &[Segment<'_>]) -> usize {
    1 + segments.iter().skip(1).filter(|s| s.gap_before > 0.0).count()
}

fn segment_width(ui: &Ui, label: &str) -> f32 {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), LABEL);
    (galley.size().x + 26.0).max(64.0)
}

/// A macOS segmented control, split into groups where a segment has `gap_before`. `selected` is
/// the shown segment, if any. Returns the index clicked this frame.
pub fn segmented(ui: &mut Ui, segments: &[Segment<'_>], selected: Option<usize>) -> Option<usize> {
    let height = 26.0;
    let (rect, _) = ui.allocate_exact_size(vec2(segmented_width(ui, segments), height), Sense::hover());
    let painter = ui.painter_at(rect.expand(2.0));
    // Each group's well.
    let mut x = rect.left();
    let mut group_start = x;
    let mut clicked = None;
    let mut wells = Vec::new();
    let mut cells = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        if i > 0 && seg.gap_before > 0.0 {
            wells.push(Rect::from_min_max(pos2(group_start, rect.top()), pos2(x + 2.0, rect.bottom())));
            x += 2.0 + seg.gap_before;
            group_start = x;
        }
        if x == group_start {
            x += 2.0;
        }
        let w = segment_width(ui, seg.label);
        cells.push(Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(w, height - 4.0)));
        x += w;
    }
    wells.push(Rect::from_min_max(pos2(group_start, rect.top()), pos2(x + 2.0, rect.bottom())));
    for well in &wells {
        painter.rect_filled(*well, CornerRadius::same(8), SEGMENT_BG);
    }
    for (i, (seg, cell)) in segments.iter().zip(&cells).enumerate() {
        let response = ui.interact(*cell, ui.scope_id().with(("kinema-segment", i)), Sense::click()).on_hover_text(seg.tooltip);
        let on = selected == Some(i);
        if on {
            painter.rect_filled(cell.translate(vec2(0.0, 0.5)), CornerRadius::same(6), Color32::from_black_alpha(70));
            painter.rect_filled(*cell, CornerRadius::same(6), seg.tint);
        } else if response.hovered() {
            painter.rect_filled(*cell, CornerRadius::same(6), Color32::from_white_alpha(12));
        }
        let color = if on { LABEL } else { LABEL_DIM };
        painter.text(cell.center(), egui::Align2::CENTER_CENTER, seg.label, FontId::proportional(13.0), color);
        if response.clicked() && !on {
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

/// A text-only button (like a link), with its own click area so nothing else in the bar takes
/// the press.
pub fn text_button(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let font = FontId::proportional(12.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let (rect, response) = ui.allocate_exact_size(galley.size() + Vec2::new(12.0, 8.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), Color32::from_white_alpha(14));
    }
    ui.painter().galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A small status dot + text, for the bridge's progress.
pub fn status_line(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 4.0, color);
        // cut short, never over the tabs: the whole text is in the tooltip
        ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(LABEL_DIM)).truncate());
    });
}
