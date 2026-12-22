//! The caption under the playhead, edited on the Program picture: a click takes it, dragging moves the track's captions,
//! a corner changes their size and a double click opens the text.
//!
//! Automation keys: the box's parts under `program.caption`, the text field `program.captionText`.

use craft::behavior::EditEvent;
use craft::behavior::geometry::{BoxAllow, BoxPart, BoxRules, BoxState};
use craft::behavior::kurbo::{Point, Rect as DocRect};
use craft::draw::ui::transform::{ApplyBy, HandlePlacement, RotateZone, TransformBox};
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus::FocusRequest;
use kinema_film_geom::Vec2;
use kinema_film_project::{Caption, CaptionStyle, ClipId, TrackId};
use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::state::Tool;

/// The caption whose text is open on the picture (`app.caption_edit`).
pub struct CaptionEdit {
    caption: ClipId,
    /// Passes the field still asks for the keyboard in: the click that opened it can give it to the canvas after it.
    ask: u8,
    /// Passes left until the field closes, once a click elsewhere or Escape ended it: what it holds comes first, as its
    /// own commit when the keyboard leaves it.
    closing: Option<u8>,
}

/// A caption shown now, and where, in document units: square pixels.
struct Shown {
    track: TrackId,
    locked: bool,
    caption: Caption,
    style: CaptionStyle,
    rect: DocRect,
    size: (f64, f64),
}

/// The captions on the picture at the playhead, the top one first.
fn shown(app: &FilmcraftApp) -> Vec<Shown> {
    let Some(seq) = app.session.active_sequence() else { return Vec::new() };
    let (w, h) = (seq.settings.width, seq.settings.height);
    let aspect = super::monitor_view::pixel_aspect(app, super::monitor::Which::Program);
    if !aspect.is_finite() || aspect <= 0.0 {
        return Vec::new();
    }
    let ph = app.session.playhead();
    seq.caption_tracks
        .iter()
        .filter(|t| t.enabled)
        .filter_map(|t| {
            let c = t.caption_at(ph)?;
            let [l, top, r, b] = kinema_film_captions::burn::caption_bounds(c, &t.style, w as usize, h as usize)?.map(f64::from);
            Some(Shown {
                track: t.id,
                locked: t.locked,
                caption: c.clone(),
                style: t.style.clone(),
                rect: DocRect::new(l * aspect, top, r * aspect, b),
                size: (f64::from(w) * aspect, f64::from(h)),
            })
        })
        .collect()
}

/// Whether a caption on the picture is the one selected: its box takes the canvas, in place of a clip's.
pub(crate) fn active(app: &FilmcraftApp) -> bool {
    let sel = &app.session.state.caption_selection;
    !sel.is_empty() && app.ui.tool == Tool::Selection && shown(app).iter().any(|s| sel.contains(&s.caption.id))
}

/// Selects the caption under the document point `at`; false when there is none.
pub(crate) fn select_at(app: &mut FilmcraftApp, at: Vec2) -> bool {
    let Some(id) = shown(app).into_iter().find(|s| s.rect.contains(Point::new(at.x, at.y))).map(|s| s.caption.id) else { return false };
    if let Err(e) = app.session.execute("captions.select", json!({"captions": [id.0]})) {
        app.ui.status = e.to_string();
        return false;
    }
    true
}

/// The style values `now` stands for, with `from` the caption at the press.
fn change(from: &Shown, part: BoxPart, start: &BoxState, now: &BoxState) -> Value {
    let middle = |b: &BoxState| Point::new(b.quad.iter().map(|p| p.x).sum::<f64>() / 4.0, b.quad.iter().map(|p| p.y).sum::<f64>() / 4.0);
    let placed = |p: Point| json!([(p.x / from.size.0).clamp(0.0, 1.0), (p.y / from.size.1).clamp(0.0, 1.0)]);
    match part {
        BoxPart::Corner(_) | BoxPart::Edge(_) => {
            let across = |b: &BoxState| (b.quad[2] - b.quad[0]).hypot();
            let ratio = if across(start) > 1e-6 { across(now) / across(start) } else { 1.0 };
            let size = (f64::from(from.style.size) * ratio).clamp(8.0, 256.0);
            json!({"size": size, "position": placed(middle(now))})
        }
        _ => json!({"position": placed(middle(now))}),
    }
}

/// The selected caption's box, or its text field while the text is open.
pub(crate) fn canvas_controls(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    if app.ui.tool != Tool::Selection || app.mask_pen.is_some() || app.ui.eyedropper.is_some() || super::follow::armed(app) {
        app.caption_edit = None;
        return;
    }
    let sel = app.session.state.caption_selection.clone();
    let Some(it) = shown(app).into_iter().find(|s| sel.contains(&s.caption.id)) else {
        app.caption_edit = None;
        return;
    };
    if app.caption_edit.as_ref().is_some_and(|e| e.caption == it.caption.id) && !it.locked {
        text_field(app, ui, &it);
        return;
    }
    app.caption_edit = None;
    let r = it.rect;
    let quad = [Point::new(r.x0, r.y0), Point::new(r.x1, r.y0), Point::new(r.x1, r.y1), Point::new(r.x0, r.y1)];
    let state = BoxState::new(quad, r.center());
    let rules = BoxRules::default().with_aspect_linked(true).with_allow(BoxAllow::new(false, false, false));
    let room = ui.max_rect();
    let merge = format!("programCaption:{}", it.track.0);
    let (track, id, locked) = (it.track, it.caption.id, it.locked);
    let out = TransformBox::new(tl!("Caption"), Bind::given(state), DocRect::new(0.0, 0.0, r.width(), r.height()), 0.0)
        .automation_key("program.caption")
        .rules(rules)
        .reference_point(false)
        .rotate_zone(RotateZone::Band)
        .handle_placement(HandlePlacement::InView)
        .press_data(std::sync::Arc::new((f64::from(it.style.size), it.size)))
        .show_at(ui, room);
    let start = out.press_state.unwrap_or(state);
    let mut from = it;
    if let Some(press) = out.press_data::<std::sync::Arc<(f64, (f64, f64))>>() {
        from.style.size = press.0 as f32;
        from.size = press.1;
    }
    let part = out.held.or(out.picked).unwrap_or(BoxPart::Inside);
    for event in out.edit.events {
        if matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. }) {
            crate::value_edit::track(app, &event);
            continue;
        }
        if locked {
            app.ui.status = tl!("track is locked").into();
            continue;
        }
        let now = event.value().copied().unwrap_or(start);
        let mut params = change(&from, part, &start, &now);
        params["track"] = json!(track.0);
        if let Err(e) = crate::value_edit::run(app, &event, "captions.setStyle", params, &merge) {
            app.ui.status = e;
        }
    }
    match out.apply {
        Some(ApplyBy::ClickOutside { .. }) => {
            if let Err(e) = app.session.execute("captions.select", json!({"captions": []})) {
                app.ui.status = e.to_string();
            }
            ui.ctx().request_discard("the caption box let go");
        }
        Some(ApplyBy::DoubleClick) if !locked => app.caption_edit = Some(CaptionEdit { caption: id, ask: 3, closing: None }),
        _ => {}
    }
}

/// The caption's text in a field over its place: a click elsewhere keeps it, Escape leaves it as it was.
fn text_field(app: &mut FilmcraftApp, ui: &mut egui::Ui, it: &Shown) {
    use craft::ui::text::TextField;

    let Some(view) = craft::ui::canvas::canvas_space(&Env::of(ui).view()).map(|space| space.view) else { return };
    let mut place = egui::Rect::from_two_pos(view.to_screen(Point::new(it.rect.x0, it.rect.y0)), view.to_screen(Point::new(it.rect.x1, it.rect.y1)));
    let grow = egui::vec2((260.0 - place.width()).max(0.0) / 2.0, (36.0 - place.height()).max(0.0) / 2.0);
    place = place.expand2(grow).intersect(ui.max_rect());
    let original = it.caption.text.clone();
    let ask = app.caption_edit.as_mut().is_some_and(|e| {
        let ask = e.ask > 0;
        e.ask = e.ask.saturating_sub(1);
        ask
    });
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(place).id_salt(("caption-text", it.caption.id.0)));
    let mut field = TextField::new(tl!("Caption text"), Bind::given(original.clone())).lines(1).max_lines(6).automation_key("program.captionText");
    if ask {
        field = field.request_focus(FocusRequest::Take);
        ui.ctx().request_repaint();
    }
    let out = field.show(&mut child);
    let left = ui.input(|i| {
        let beside = i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| !out.response.rect.contains(p));
        beside || i.key_pressed(egui::Key::Escape)
    });
    let mut over = false;
    if let Some(edit) = app.caption_edit.as_mut() {
        match &mut edit.closing {
            Some(0) => over = true,
            Some(n) => *n -= 1,
            None if left && !ask => edit.closing = Some(2),
            None => {}
        }
        if edit.closing.is_some() {
            ui.ctx().request_repaint();
        }
    }
    for event in &out.events {
        match event {
            EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => {
                if *after != original
                    && let Err(e) = app.session.execute("captions.setText", json!({"caption": it.caption.id.0, "text": after}))
                {
                    app.ui.status = e.to_string();
                }
                over = true;
            }
            EditEvent::Cancel { .. } => over = true,
            _ => {}
        }
    }
    if over {
        app.caption_edit = None;
    }
}
