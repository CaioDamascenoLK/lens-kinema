//! What came from the Motion floor to the Edit floor, driven through the control channel: its
//! effects in the Effects panel, the ready-made text animations, the large Graph Editor and its
//! wiggle.
//!
//! With `FILMCRAFT_UI_SHOTS=<dir>` each test also leaves a picture of the window there.

use crate::support::{Drive, Launch, builder, demo_session, driver, reveal_in_panel, save_shot, shots_dir, with_shots};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use kinema_film_project::{ClipId, TextMove, TextUnit, TrackItem};
use serde_json::json;

driver!(Driver);

impl Driver {
    fn demo() -> Self {
        Self::open(demo_session(), with_shots(builder()))
    }

    fn item(&mut self, clip: u64) -> TrackItem {
        self.app().session.active_sequence().and_then(|q| q.find_item(ClipId(clip)).map(|(_, it)| it.clone())).expect("the clip")
    }

    /// The first clip of the first video track, selected, with the playhead on it.
    fn first_clip(&mut self) -> u64 {
        let (clip, start) = {
            let q = self.app().session.active_sequence().expect("a sequence");
            let it = &q.video_tracks[0].items[0];
            (it.id, it.start)
        };
        self.app().session.state.selection = vec![clip];
        self.exec("playhead.set", json!({"time": start.0 + 254_016_000_000i64 / 2}));
        self.frames(3);
        clip.0
    }

    /// Opens the list `id` and picks the row `label`.
    fn pick(&mut self, id: &str, label: &str) {
        reveal_in_panel(self, id);
        self.ok("ui.click", json!({"id": id}));
        self.frames(4);
        self.harness.get_by_role_and_label(Role::ListBoxOption, label).click();
        self.frames(4);
    }

    fn picture(&mut self, name: &str) {
        if shots_dir().is_some() {
            save_shot(self, 8, &format!("{name}.png"));
        }
    }
}

#[test]
fn a_motion_effect_is_applied_and_shows_its_controls() {
    let mut d = Driver::demo();
    let clip = d.first_clip();
    d.exec("effects.apply", json!({"clip": clip, "effect": "ec.sim.ccparticleworld"}));
    d.frames(4);
    let at = d.item(clip).effects.iter().position(|e| e.effect == "ec.sim.ccparticleworld").expect("applied");
    assert!(d.item(clip).effects[at].params.len() > 40);
    d.exec("playhead.set", json!({"seconds": 2.5}));
    d.frames(10);
    d.picture("motion-effect");
}

#[test]
fn a_title_gets_a_way_in_and_out_from_its_properties() {
    let mut d = Driver::demo();
    d.ok("ui.set", json!({"workspace": "Captions and Graphics"}));
    d.exec("playhead.set", json!({"seconds": 2}));
    let r = d.exec("graphics.newText", json!({"text": "Oi mundo novo"}));
    let clip = r["clip"].as_u64().unwrap();
    d.frames(4);
    let of = |d: &mut Driver| d.item(clip).graphic.and_then(|m| m.animation).unwrap_or_default();
    d.pick("graphics.animation.enter", TextMove::Pop.label());
    assert_eq!((of(&mut d).enter, of(&mut d).exit), (TextMove::Pop, TextMove::None));
    d.pick("graphics.animation.exit", TextMove::Rise.label());
    d.pick("graphics.animation.by", TextUnit::Letter.label());
    let a = of(&mut d);
    assert_eq!((a.enter, a.exit, a.by), (TextMove::Pop, TextMove::Rise, TextUnit::Letter));
    assert!(d.has("graphics.animation.enterSeconds"));
    d.exec("playhead.set", json!({"seconds": 2.25}));
    d.frames(4);
    d.picture("text-animation");
}

#[test]
fn the_graph_editor_shows_moves_and_wiggles_a_property() {
    let mut d = Driver::demo();
    let clip = d.first_clip();
    let motion = d.item(clip).effects.iter().position(|e| e.effect == "motion").unwrap();
    let start = d.item(clip).start.0;
    for (seconds, value) in [(0.5, 60.0), (1.5, 140.0), (2.5, 90.0)] {
        d.exec("playhead.set", json!({"time": start + (seconds * 254_016_000_000.0) as i64}));
        d.exec("effects.setParam", json!({"clip": clip, "effect": motion, "param": "scale", "value": value, "keyframe": true}));
    }
    d.ok("ui.menu.invoke", json!({"id": "window.panel.GraphEditor"}));
    d.frames(5);
    assert!(d.has("graphEditor.graph"), "the panel shows the property that moves");
    let keys = |d: &mut Driver| d.item(clip).effects[motion].params["scale"].keyframes.clone();
    let before = keys(&mut d);
    assert_eq!(before.len(), 3);
    d.picture("graph-editor");
    // the middle key, dragged up and to the right
    let id = d.ids("graphEditor.graph").into_iter().find(|i| i.contains(&before[1].time.0.to_string())).unwrap_or_else(|| panic!("the middle key has an id: {:?}", d.ids("graphEditor")));
    let r = d.expect_rect(&id);
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    d.ok("ui.click", json!({"x": x, "y": y}));
    d.frames(3);
    d.ok("ui.drag", json!({"from": {"x": x, "y": y}, "to": {"x": x + 40.0, "y": y + 30.0}, "steps": 6}));
    d.frames(4);
    let after = keys(&mut d);
    assert_eq!(after.len(), 3);
    assert!(after[1].time > before[1].time && after[1].value.as_f64() < before[1].value.as_f64(), "{before:?} {after:?}");
    d.ok("ui.click", json!({"id": "graphEditor.wiggle"}));
    d.frames(4);
    assert!(d.item(clip).effects[motion].params["scale"].wiggle.is_some());
    assert!(d.has("graphEditor.wiggle.frequency") && d.has("graphEditor.wiggle.amount"));
    d.picture("graph-editor-wiggle");
    d.ok("ui.click", json!({"id": "graphEditor.wiggle"}));
    d.frames(4);
    assert!(d.item(clip).effects[motion].params["scale"].wiggle.is_none());
}

/// A stray Z left the timeline only zooming: Z again and Escape both give the arrow back.
#[test]
fn z_again_or_escape_leaves_the_zoom_tool() {
    let mut d = Driver::demo();
    use kinema_film_ui_egui::state::Tool;
    for leave in ["Z", "Escape"] {
        d.ok("ui.key", json!({"key": "Z"}));
        d.frames(3);
        assert_eq!(d.app().ui.tool, Tool::Zoom);
        d.ok("ui.key", json!({"key": leave}));
        d.frames(3);
        assert_eq!(d.app().ui.tool, Tool::Selection, "{leave}");
    }
}
