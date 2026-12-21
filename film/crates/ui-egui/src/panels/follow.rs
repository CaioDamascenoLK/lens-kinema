//! Follow with Camera, from the interface: a small form (what, how close, for how long), then a click on the target in
//! the Program monitor. The engine's `clip.follow` finds it from there on and writes the camera's keyframes.

use craft::color_ui::ui::{EyedropperOptions, EyedropperTool};
use craft::theme::Srgba;
use craft_ui::canvas::CanvasTool;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

use kinema_film_geom::Vec2;
use kinema_film_project::{ClipId, TrackKind};

use super::command_forms::{Accepted, FormOwner};
use crate::FilmcraftApp;

/// The click the Program monitor waits for (`app.follow`).
#[derive(Default)]
pub struct FollowSession {
    armed: Option<Armed>,
}

struct Armed {
    /// `clip.follow`'s parameters, all but the point.
    params: Value,
    clip: ClipId,
    /// The pointer's place on the picture, in the canvas's square pixels.
    at: Arc<Mutex<Option<[f64; 2]>>>,
    /// The monitor's crosshair: a tool that picks a place and leaves on Escape.
    tool: EyedropperTool<'static>,
    focus: bool,
}

/// The first selected video clip, or the top one under the playhead when no video clip is selected.
fn target_clip(app: &FilmcraftApp) -> Option<ClipId> {
    let seq = app.session.active_sequence()?;
    let video = |c: &ClipId| seq.find_item(*c).and_then(|(t, _)| seq.track(t)).is_some_and(|t| t.kind == TrackKind::Video);
    let ph = app.session.playhead();
    let under = || seq.video_tracks.iter().rev().filter(|t| t.enabled).find_map(|t| t.items.iter().find(|i| i.enabled && i.start <= ph && ph < i.end()));
    app.session.state.selection.iter().copied().find(video).or_else(|| under().map(|i| i.id))
}

struct Owner(ClipId);

impl FormOwner for Owner {
    fn accept(&mut self, app: &mut FilmcraftApp, ctx: &egui::Context, result: &craft::ui::patterns::form_dialogs::ParamResult) -> Accepted {
        let number = |key: &str, default: f64| result.fields.number(key).unwrap_or(default);
        let params = json!({
            "clip": self.0.0,
            "target": result.fields.text("target").unwrap_or("object"),
            "zoom": number("zoom", 200.0),
            "length": number("length", 4.0),
            "smooth": number("smooth", 0.35),
        });
        result.remember(ctx);
        arm(app, self.0, params);
        Accepted::Close
    }
}

/// `clip.followCamera`: with a `point` it goes straight to the engine; without one it asks how, then waits for a click.
pub(crate) fn open(app: &mut FilmcraftApp, ctx: &egui::Context, params: &Value) -> Result<Value, String> {
    use craft::ui::contract::Bind;
    use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind};
    use craft::ui::runtime::env::UnitKind;

    if params.get("point").is_some() {
        return app.session.execute("clip.follow", params.clone()).map_err(|e| e.to_string());
    }
    let clip = target_clip(app).ok_or_else(|| tl!("Select a video clip to follow something in it").to_string())?;
    disarm(app);
    let form = HostedParamDialog::new(ctx, "followCamera", DialogFields::new(), |fields| {
        let targets = vec![("object".into(), tl!("Face, hand or object").into()), ("pointer".into(), tl!("Mouse pointer").into())];
        ParamDialog::new(
            "followCamera",
            tl!("Follow with Camera"),
            vec![
                Param::new("target", tl!("Follow"), ParamKind::choice(targets, Some("object".into()))),
                Param::number("zoom", tl!("Zoom"), 200.0, 10.0, 0).bounds(Some(100.0), Some(1000.0)).unit(UnitKind::Percent),
                Param::number("length", tl!("Length"), 4.0, 0.5, 1).bounds(Some(0.2), Some(3600.0)).unit(UnitKind::Seconds),
                Param::number("smooth", tl!("Smoothness"), 0.35, 0.05, 2).bounds(Some(0.0), Some(5.0)).unit(UnitKind::Seconds),
            ],
        )
        .values(Bind::bound(fields))
    });
    super::command_forms::open(app, ctx, form, Box::new(Owner(clip)))
}

/// Wait for a click in the Program monitor.
fn arm(app: &mut FilmcraftApp, clip: ClipId, params: Value) {
    crate::panels::eyedropper::disarm(app);
    let at: Arc<Mutex<Option<[f64; 2]>>> = Arc::default();
    let seen = at.clone();
    let mut options = EyedropperOptions::default();
    options.show_ring = false;
    let tool = EyedropperTool::new(options, move |point, _, _| {
        if !point[0].is_finite() || !point[1].is_finite() {
            return None;
        }
        if let Ok(mut at) = seen.lock() {
            *at = Some(point);
        }
        Some(Srgba::rgb(1.0, 1.0, 1.0))
    })
    .crosshair()
    .escape_dismisses();
    app.follow.armed = Some(Armed { params, clip, at, tool, focus: true });
    app.show_panel(crate::dock::PanelKind::Program);
    app.ui.status = tl!("Click what the camera should follow in the Program monitor. Esc cancels.").into();
}

pub(crate) fn disarm(app: &mut FilmcraftApp) {
    app.follow.armed = None;
}

pub(crate) fn armed(app: &FilmcraftApp) -> bool {
    app.follow.armed.is_some()
}

/// Whether the monitor should take the keyboard, once, so that Escape reaches the tool.
pub(crate) fn wants_focus(app: &mut FilmcraftApp) -> bool {
    app.follow.armed.as_mut().is_some_and(|a| std::mem::take(&mut a.focus))
}

pub(crate) fn tool(app: &mut FilmcraftApp) -> Option<&mut dyn CanvasTool> {
    app.follow.armed.as_mut().map(|a| &mut a.tool as &mut dyn CanvasTool)
}

/// After the monitor ran the tool: a click starts the search, Escape ends the wait.
pub(crate) fn finish(app: &mut FilmcraftApp) {
    let Some(armed) = app.follow.armed.as_mut() else { return };
    if armed.tool.cancelled() {
        disarm(app);
        app.ui.status = String::new();
        return;
    }
    if armed.tool.take().is_none() {
        return;
    }
    let point = armed.at.lock().ok().and_then(|mut at| at.take());
    let (clip, mut params) = (armed.clip, armed.params.clone());
    let Some(point) = point else { return };
    let time = app.session.playhead();
    let place = app.session.active_sequence().and_then(|q| q.find_item(clip)).map(|(_, it)| it.clone()).and_then(|it| {
        let to_doc = super::masks::clip_to_doc(app, &it, super::effect_controls::effect_time_now(&it, time))?;
        let p = to_doc.inverse() * craft::behavior::kurbo::Point::new(point[0], point[1]);
        let size = kinema_film_render::source_size(&app.session.project, it.item)?;
        let inside = p.x >= 0.0 && p.y >= 0.0 && p.x < f64::from(size.0) && p.y < f64::from(size.1);
        inside.then_some(Vec2::new(p.x, p.y))
    });
    let Some(place) = place else {
        // the wait goes on: the click was beside the clip's picture
        app.ui.status = tl!("Click on the clip's picture").into();
        return;
    };
    disarm(app);
    params["point"] = json!([place.x, place.y]);
    params["time"] = json!(time.0);
    app.ui.status = match app.session.execute("clip.follow", params) {
        Ok(_) => tl!("Looking for the target in the next frames…").into(),
        Err(e) => e.to_string(),
    };
}
