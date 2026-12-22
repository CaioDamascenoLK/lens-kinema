//! The Graph Editor panel (Window ▸ Graph Editor): one property of the selected clip over the whole
//! panel, its keyframes and handles dragged in time and value, and its wiggle.
//!
//! It shares its zoom and its keyframe selection with Effect Controls, whose rows hold the same
//! graphs in small.
//!
//! Automation ids: `graphEditor.property`, `graphEditor.previousKey|toggleKey|nextKey`,
//! `graphEditor.wiggle`, `graphEditor.wiggle.frequency|amount`, `graphEditor.graph`.

use craft::behavior::IconId;
use craft::timeline::ui::{RulerLook, TimelineRuler, TimelineView};
use craft::timeline::{FollowMode, TimeFormat, TimeRange};
use craft::ui::buttons::IconButton;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::layout_components::Row;
use craft::ui::pickers::{Select, SelectLook};
use craft::ui::sections::Panel;
use craft::ui::text::{NumberField, NumberFit};
use egui::Rect;
use kinema_film_project::{EffectInstance, ParamDef, TrackItem};
use kinema_film_time::Tick;
use serde_json::{Value, json};

use super::{ParamAt, effect_time_now, graphs, keys, rows, selected_clips, zoom};
use crate::FilmcraftApp;

/// The ruler's height over the graph.
const RULER: f32 = 22.0;

/// One property that has a graph: where it is and what the list calls it.
struct Property {
    effect: usize,
    mask: Option<usize>,
    def: &'static ParamDef,
    name: String,
    moves: bool,
}

impl Property {
    fn key(&self) -> String {
        format!("{}:{}:{}", self.effect, self.mask.map_or_else(String::new, |m| m.to_string()), self.def.id)
    }
}

/// The properties of `it` a graph can show, the ones that move first.
fn properties(it: &TrackItem) -> Vec<Property> {
    let tr = |s: &'static str| crate::i18n::I18N.t(crate::i18n::lang(), s).to_owned();
    let mut out = Vec::new();
    for (effect, e) in it.effects.iter().enumerate() {
        let Some(d) = e.def().filter(|_| !kinema_film_project::graphic::is_layer(e)) else { continue };
        let graphable = |p: Option<&kinema_film_project::Param>, pd: &ParamDef| p.filter(|p| pd.animatable && rows::is_graphable(&p.value)).map(|p| p.moves());
        for def in &d.params {
            if let Some(moves) = graphable(e.params.get(def.id), def) {
                out.push(Property { effect, mask: None, def, name: format!("{} \u{203a} {}", tr(d.name), rows::param_label(def)), moves });
            }
        }
        for (m, mask) in e.masks.iter().enumerate() {
            for def in kinema_film_project::mask::mask_param_defs() {
                if let Some(moves) = graphable(mask.param(def.id), def) {
                    out.push(Property { effect, mask: Some(m), def, name: format!("{} \u{203a} {}", mask.name, rows::param_label(def)), moves });
                }
            }
        }
    }
    out.sort_by_key(|p| !p.moves);
    out
}

fn param<'a>(e: &'a EffectInstance, p: &Property) -> Option<&'a kinema_film_project::Param> {
    match p.mask {
        Some(m) => e.masks.get(m).and_then(|m| m.param(p.def.id)),
        None => e.params.get(p.def.id),
    }
}

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let clips = selected_clips(app);
    let found = clips.first().map(|(clip, it, _)| (*clip, it, properties(it)));
    let (Some((clip, it, all)), Some(seq)) = (found, app.session.active_sequence()) else {
        crate::panels::empty_state(tl!("Select a clip to see how its properties move")).show(ui);
        return;
    };
    let format = TimeFormat::timecode(seq.settings.frame_rate.sane()).drop_frame(seq.settings.drop_frame).display(seq.settings.display);
    let ids: Vec<_> = clips.iter().map(|(clip, _, _)| *clip).collect();
    keys::prune(app, &ids);
    // the property of the last keyframe picked, wherever it was picked; then the one chosen here; then one that moves
    let picked = app.ui.keyframe_selection.last().filter(|k| k.clip == clip.0).and_then(|k| all.iter().position(|p| p.effect == k.effect && p.mask == k.mask && p.def.id == k.param));
    let Some(at) = picked.or_else(|| all.iter().position(|p| p.key() == app.ui.graph_property)).or((!all.is_empty()).then_some(0)) else {
        crate::panels::empty_state(tl!("Select a clip to see how its properties move")).show(ui);
        return;
    };
    let shown = &all[at];
    let Some(e) = it.effects.get(shown.effect) else { return };
    let Some(p) = param(e, shown) else { return };
    let mut run: Vec<(&str, Value)> = Vec::new();
    let mut own = json!({"clip": clip.0, "effect": shown.effect, "param": shown.def.id});
    if let Some(m) = shown.mask {
        own["mask"] = json!(m);
    }
    let with = |more: Value| {
        let mut v = own.clone();
        if let (Some(v), Some(more)) = (v.as_object_mut(), more.as_object()) {
            v.extend(more.clone());
        }
        v
    };
    let playhead = app.session.playhead();
    let mut choose = None;
    Panel::new(tl!("Graph Editor")).show_at(ui, rect, |ui, _| {
        Row::new().wrap(true).show(ui, |ui, _| {
            let entries: Vec<_> = all.iter().map(|p| Entry::new(p.key(), if p.moves { format!("\u{25c6} {}", p.name) } else { p.name.clone() })).collect();
            if let Some(key) = Select::new(tl!("Property"), Bind::given(shown.key()), &entries)
                .look(SelectLook::Fitted)
                .sizing(Sizing::Content)
                .automation_key("graphEditor.property")
                .show(ui)
                .value()
            {
                choose = Some(key.clone());
            }
            let now = effect_time_now(it, playhead);
            let here = p.keyframes.iter().any(|k| k.time == now);
            let label = if here { tl!("Remove Keyframe") } else { tl!("Add Keyframe") };
            if IconButton::new(IconId::new(if here { "key_linear_filled" } else { "diamond" })).label(label).automation_key("graphEditor.toggleKey").show(ui).clicked() {
                // the first keyframe of a still property switches its animation on
                let command = if p.is_animated() { "effects.addKeyframe" } else { "effects.toggleAnimation" };
                run.push((command, own.clone()));
            }
            let mut on = p.wiggle.is_some();
            if Checkbox::new(Bind::bound(&mut on)).label(tl!("Wiggle").to_owned()).automation_key("graphEditor.wiggle").show(ui).value().is_some() {
                run.push(("effects.setWiggle", with(json!({"off": p.wiggle.is_some()}))));
            }
            if let Some(w) = p.wiggle {
                for (key, name, value, unit, top) in
                    [("frequency", tl!("Times per second"), w.frequency, tl!("times/s"), 30.0), ("amount", tl!("Amount"), w.amount, "", 100_000.0)]
                {
                    let field = NumberField::new(name.to_owned(), Bind::given(Some(value)))
                        .range(0.0..=top)
                        .scrub_step(if key == "frequency" { 0.05 } else { 0.5 })
                        .fixed_decimals(1)
                        .unit(unit)
                        .fit(NumberFit::Value)
                        .sizing(Sizing::Content)
                        .automation_key(format!("graphEditor.wiggle.{key}"))
                        .show(ui);
                    if let Some(v) = field.edit.events.landed().copied().flatten() {
                        run.push(("effects.setWiggle", with(json!({(key): v}))));
                    }
                }
            }
        });
        // the panel's body scrolls, so its own height has no end: the graph ends with the panel
        let body = ui.available_rect_before_wrap();
        let body = Rect::from_min_max(body.min, egui::pos2(body.right(), body.bottom().min(rect.bottom() - 8.0)));
        if body.height() < RULER * 3.0 || body.width() < 60.0 {
            return;
        }
        let end = it.start + Tick(it.duration.0.max(1));
        let range = TimeRange::from_bounds(it.start, end);
        let area = zoom::KeyframeArea::new(clip, range, body.width());
        let before = area.view(app);
        let mut view = before;
        let line = area.playhead(playhead);
        TimelineView::new(tl!("Graph Editor"), Bind::bound(&mut view), format, end).follow(FollowMode::None, false, line).show_at(ui, body, |ui, _| {
            let ruler = Rect::from_min_max(body.min, egui::pos2(body.right(), body.top() + RULER));
            let scrub = TimelineRuler::new(tl!("Time ruler"), Bind::given(playhead)).look(RulerLook::Lane).automation_key("graphEditor.ruler").show_at(ui, ruler);
            for event in &scrub.playhead.events {
                if let Some(time) = event.value() {
                    app.stop_for_scrub();
                    app.session.set_playhead(*time);
                }
            }
            let plot = Rect::from_min_max(egui::pos2(body.left(), ruler.bottom()), body.max);
            graphs::full(app, ui, ParamAt { clip, it, idx: shown.effect, e, mask: shown.mask, pd: shown.def }, plot, line);
        });
        area.keep(app, before, view);
    });
    if let Some(key) = choose {
        // a keyframe picked in the other property would bring it back
        app.ui.keyframe_selection.clear();
        app.ui.graph_property = key;
    } else if picked.is_some() {
        app.ui.graph_property = shown.key();
    }
    for (command, params) in run {
        if let Err(error) = app.session.execute(command, params) {
            app.ui.status = error.to_string();
        }
    }
}
