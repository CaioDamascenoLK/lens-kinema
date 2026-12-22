//! Captions as in a phone editor: ready-made looks, short captions, the caption moved and rewritten on the picture, and
//! captions turned into clips.

use crate::support::{Drive, Launch, builder, demo_session, driver, f32x4, reveal_in_panel};
use kinema_film_project::{CaptionAnimation, CaptionTrack};
use serde_json::json;

driver! {
    Driver;
    fn after_ok(&mut self) {
        self.frames(2);
    }
}

impl Driver {
    fn track(&self) -> CaptionTrack {
        self.harness.state().session.active_sequence().unwrap().caption_tracks[0].clone()
    }
    fn undo_len(&self) -> usize {
        self.harness.state().session.history.undo.len()
    }
    /// The demo with one caption on screen, selected, and the Captions tab shown.
    fn with_caption() -> Driver {
        // frames 1/60 s apart, so that two clicks make a double click
        let mut d = Driver::open(demo_session(), builder().with_step_dt(1.0 / 60.0));
        for (command, params) in [
            ("captions.newTrack", json!({})),
            ("captions.add", json!({"time": 0, "durationSeconds": 4, "text": "roubar a lua hoje de noite"})),
            ("playhead.set", json!({"seconds": 0.5})),
        ] {
            d.ok("engine.execute", json!({"command": command, "params": params}));
        }
        let id = d.track().captions[0].id;
        d.ok("engine.execute", json!({"command": "captions.select", "params": {"captions": [id.0]}}));
        d.ok("ui.panel.show", json!({"panel": "Text"}));
        d.click("text.tab.Captions");
        d.frames(4);
        d
    }
    /// The middle of the caption on the screen.
    fn caption_at(&mut self) -> egui::Pos2 {
        let pic = f32x4(self.expect_rect("program.picture"));
        let (track, seq) = (self.track(), self.harness.state().session.active_sequence().unwrap().settings.clone());
        let b = kinema_film_captions::burn::caption_bounds(&track.captions[0], &track.style, seq.width as usize, seq.height as usize).unwrap();
        let (x, y) = ((b[0] + b[2]) / 2.0 / seq.width as f32, (b[1] + b[3]) / 2.0 / seq.height as f32);
        egui::pos2(pic[0] + pic[2] * x, pic[1] + pic[3] * y)
    }
}

#[test]
fn looks_short_captions_and_elements_are_one_click_each() {
    let mut d = Driver::with_caption();
    reveal_in_panel(&mut d, "text.captions.look.jump");
    d.click("text.captions.look.jump");
    d.frames(2);
    assert_eq!(d.track().style.animation, CaptionAnimation::Bounce);
    reveal_in_panel(&mut d, "text.captions.breakUp");
    d.click("text.captions.breakUp");
    d.frames(2);
    let texts: Vec<String> = d.track().captions.iter().map(|c| c.text.clone()).collect();
    assert_eq!(texts, ["roubar a lua", "hoje de noite"]);
    // nothing selected: the caption under the playhead
    reveal_in_panel(&mut d, "text.captions.toElement");
    d.click("text.captions.toElement");
    d.frames(2);
    assert_eq!(d.track().captions.len(), 1, "it left the caption track");
}

#[test]
fn a_caption_is_dragged_on_the_picture() {
    let mut d = Driver::with_caption();
    let from = d.caption_at();
    let undo = d.undo_len();
    let pic = f32x4(d.expect_rect("program.picture"));
    d.ok("ui.drag", json!({"from": {"x": from.x, "y": from.y}, "to": {"x": from.x, "y": from.y - pic[3] * 0.4}, "steps": 8}));
    d.frames(3);
    let place = d.track().style.position.expect("it was moved");
    assert!((place[0] - 0.5).abs() < 0.03 && place[1] < 0.65, "{place:?}");
    let now = d.caption_at();
    assert!((now.y - (from.y - pic[3] * 0.4)).abs() < 4.0, "it stands where it was dropped: {now:?}");
    assert_eq!(d.undo_len(), undo + 1, "one undo step");
}

impl Driver {
    fn open_text(&mut self) {
        let at = self.caption_at();
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for event in [egui::Event::PointerMoved(at), button(true), button(false), button(true), button(false)] {
            self.harness.input_mut().events.push(event);
            self.harness.step();
        }
        self.frames(5);
        assert!(self.has("program.captionText"), "the text field is open");
    }
    fn click_beside(&mut self) {
        let pic = f32x4(self.expect_rect("program.picture"));
        self.ok("ui.click", json!({"x": pic[0] + pic[2] * 0.1, "y": pic[1] + pic[3] * 0.1}));
        self.frames(6);
    }
}

#[test]
fn a_double_click_opens_the_text_on_the_picture() {
    let mut d = Driver::with_caption();
    d.open_text();
    d.ok("ui.key", json!({"key": "Cmd+A"}));
    d.ok("ui.type", json!({"text": "devolver a lua"}));
    d.frames(2);
    d.click_beside();
    assert_eq!(d.track().captions[0].text, "devolver a lua");
    assert!(!d.has("program.captionText"));
}

#[test]
fn a_text_left_as_it_was_closes_without_an_edit() {
    let mut d = Driver::with_caption();
    let undo = d.undo_len();
    d.open_text();
    d.click_beside();
    assert!(!d.has("program.captionText"), "a click elsewhere closes it");
    assert_eq!(d.undo_len(), undo);
}
