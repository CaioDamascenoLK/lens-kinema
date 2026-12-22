//! Headless UI tests of transcribing in the background from the Text panel: the progress shows,
//! the editor stays responsive, Cancel stops it without a change, and a finished run stores the
//! transcript.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::support::{Drive, Launch, builder, demo_session, driver};
use craft_asr::transcribe::{Options, ProgressFn, SpeechError, Transcriber, Transcript};
use kinema_film_engine::project::Transcript as Saved;
use serde_json::json;

driver!(Driver);

/// A recogniser that works until `release` is set (or it is cancelled), then returns its words.
struct Slow {
    release: Arc<AtomicBool>,
}

impl Transcriber for Slow {
    fn id(&self) -> String {
        "slow".into()
    }
    fn transcribe(&self, _: &[f32], _: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError> {
        for _ in 0..2000 {
            if !progress(0.5, "Transcribing") {
                return Err(SpeechError::Cancelled);
            }
            if self.release.load(Ordering::Relaxed) {
                let mut t = Saved { language: "en".into(), ..Default::default() };
                // a word every second: the clips on the timeline start inside their media, not at its first word
                for i in 0..30 {
                    let at = |x: f64| kinema_film_engine::time::Tick::from_seconds_f64(f64::from(i) + x);
                    t.words.push(kinema_film_engine::project::Word::new("Hello", at(0.0), at(0.5)));
                }
                return Ok(kinema_film_engine::transcript::to_asr(t));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Err(SpeechError::Cancelled)
    }
}

#[test]
fn transcribing_runs_in_the_background_with_progress_and_cancel() {
    let mut d = Driver::open(demo_session(), builder().with_step_dt(1.0 / 60.0));
    let release = Arc::new(AtomicBool::new(false));
    d.app().session.transcriber = Some(Arc::new(Slow { release: release.clone() }));
    d.ok("ui.panel.show", json!({"panel": "Text"}));
    d.frames(3);
    d.click("text.tab.Transcript");
    d.click("text.transcript.generate");
    // the click returns at once: the panel shows the progress while it runs
    assert!(d.has("text.transcribing.progress"), "the progress shows");
    assert!(d.app().session.project.transcripts.is_empty());
    // The panel receives the source separately from the step it translates.
    let mut stage = None;
    for _ in 0..200 {
        stage = d.app().session.transcribe_jobs.first().and_then(|job| job.stage());
        if stage.as_ref().is_some_and(|(_, step)| step == "Transcribing") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(matches!(stage, Some((name, step)) if !name.is_empty() && step == "Transcribing"));
    d.frames(1);
    // Cancel stops it, and nothing is stored
    d.click("text.transcribing.cancel");
    for _ in 0..200 {
        d.frames(1);
        if kinema_film_engine::transcript::running_job(&d.app().session).is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(kinema_film_engine::transcript::running_job(&d.app().session).is_none(), "stopped");
    assert!(d.app().session.project.transcripts.is_empty(), "a cancelled run changes nothing");

    // again, and let it finish: the transcript is stored
    d.frames(3);
    d.click("text.transcript.generate");
    assert!(d.has("text.transcribing.progress"));
    release.store(true, Ordering::Relaxed);
    for _ in 0..400 {
        d.frames(1);
        if !d.app().session.project.transcripts.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!d.app().session.project.transcripts.is_empty(), "the finished run stores its transcript");
}

/// Legendar automaticamente in the Captions tab, where captions are looked for: one click transcribes, showing its
/// progress, and the caption track appears when it ends.
#[test]
fn auto_captions_in_the_captions_tab_make_the_track_by_themselves() {
    let mut d = Driver::open(demo_session(), builder().with_step_dt(1.0 / 60.0));
    let release = Arc::new(AtomicBool::new(false));
    d.app().session.transcriber = Some(Arc::new(Slow { release: release.clone() }));
    d.ok("ui.panel.show", json!({"panel": "Text"}));
    d.frames(3);
    d.click("text.tab.Captions");
    d.frames(3);
    d.click("text.captions.autoCaptions");
    d.frames(2);
    assert!(d.has("text.transcribing.progress"), "its progress shows");
    release.store(true, Ordering::Relaxed);
    for _ in 0..400 {
        d.frames(1);
        if d.app().session.active_sequence().is_some_and(|q| !q.caption_tracks.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let made = d.app().session.active_sequence().unwrap().caption_tracks.first().is_some_and(|t| !t.captions.is_empty());
    assert!(made, "the captions are on the timeline: {:?}", d.app().session.jobs.last().map(kinema_film_engine::Job::to_json));
}

/// Refazer legendas in the Captions tab: picks the model, keeps it for next time, and fills the same track again.
#[test]
fn redo_captions_fills_the_same_track_with_the_model_picked() {
    let mut d = Driver::open(demo_session(), builder().with_step_dt(1.0 / 60.0));
    let release = Arc::new(AtomicBool::new(true));
    d.app().session.transcriber = Some(Arc::new(Slow { release }));
    let track = d.ok("engine.execute", json!({"command": "captions.newTrack", "params": {}}));
    d.ok("ui.panel.show", json!({"panel": "Text"}));
    d.frames(3);
    d.click("text.tab.Captions");
    d.frames(3);
    d.click("text.captions.redo");
    d.frames(4);
    d.click("text.captions.redo.whisper-small");
    let filled = |d: &mut Driver| d.app().session.active_sequence().unwrap().caption_tracks.iter().any(|t| !t.captions.is_empty());
    for _ in 0..400 {
        d.frames(1);
        if filled(&mut d) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(filled(&mut d), "the captions are made again: {track} {:?}", d.app().session.jobs.last().map(kinema_film_engine::Job::to_json));
    assert_eq!(d.app().session.active_sequence().unwrap().caption_tracks.len(), 1, "in the track that was there");
    assert_eq!(d.app().session.prefs.media_analysis.whisper_model, "whisper-small");
}
