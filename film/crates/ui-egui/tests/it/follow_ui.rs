//! Follow with Camera from the interface: the form, the click on the target in the Program monitor, and the search the
//! engine starts from it.

use crate::support::{Drive, Launch, driver, f32x4};
use serde_json::json;

driver! {
    Driver;
    fn after_ok(&mut self) {
        self.frames(2);
    }
}

impl Driver {
    fn status(&self) -> String {
        self.harness.state().ui.status.clone()
    }
    fn searches(&self) -> usize {
        self.harness.state().session.jobs.iter().filter(|j| j.label.contains("Follow")).count()
    }
    /// The clip selected, the form accepted: the monitor waits for its click.
    fn aim(&mut self) {
        let clip = self.harness.state().session.active_sequence().unwrap().video_tracks[0].items[0].id;
        self.ok("engine.execute", json!({"command": "timeline.select", "params": {"clips": [clip.0]}}));
        self.ok("ui.menu.invoke", json!({"id": "clip.followCamera"}));
        self.frames(3);
        self.click("followCamera.ok");
        self.frames(3);
        assert!(self.status().contains("Program monitor"), "it says what to do next: {:?}", self.status());
    }
}

#[test]
fn a_click_in_the_program_monitor_starts_the_camera() {
    let mut d = Driver::demo();
    d.aim();
    assert_eq!(d.searches(), 0, "nothing starts before the click");
    let r = f32x4(d.expect_rect("program.picture"));
    // off the middle, where the clip's own handles do not matter and the picture is not even
    d.ok("ui.click", json!({"x": r[0] + r[2] * 0.4, "y": r[1] + r[3] * 0.45}));
    d.frames(4);
    assert_eq!(d.searches(), 1, "one click, one search: {:?}", d.status());
    // the next click is an ordinary one again
    d.ok("ui.click", json!({"x": r[0] + r[2] * 0.5, "y": r[1] + r[3] * 0.5}));
    d.frames(4);
    assert_eq!(d.searches(), 1);
}

#[test]
fn escape_leaves_the_wait() {
    let mut d = Driver::demo();
    d.aim();
    d.ok("ui.key", json!({"key": "Escape"}));
    d.frames(3);
    let r = f32x4(d.expect_rect("program.picture"));
    d.ok("ui.click", json!({"x": r[0] + r[2] * 0.4, "y": r[1] + r[3] * 0.45}));
    d.frames(4);
    assert_eq!(d.searches(), 0);
}
