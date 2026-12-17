//! The bridge between the two floors: a composition made on the Motion floor becomes a clip on
//! the Edit floor's timeline.
//!
//! It renders the active composition through the Motion engine's render queue (ProRes, so the
//! picture keeps its quality and its alpha), waits for it without blocking the window, then
//! imports the file into the Edit project and puts it on the timeline at the playhead (or in a
//! new sequence when none is open).
//!
//! The steps go through two small traits so the logic is tested without a window or a GPU.

use std::path::{Path, PathBuf};

/// What the bridge needs from the Motion engine.
pub trait MotionSide {
    /// The active composition's name, if a composition is open.
    fn active_comp_name(&self) -> Option<String>;
    /// Adds the active composition to the render queue with `output` as its file and starts the
    /// render without waiting, holding back the other queued items so only this one renders.
    /// Returns the new item's id and the ids of the items held back.
    fn start_render(&mut self, output: &Path) -> Result<(u64, Vec<u64>), String>;
    /// Where the render of `item` stands.
    fn render_state(&mut self, item: u64) -> RenderState;
    /// After the render: takes `item` out of the queue and queues the `held` items again.
    fn finish_render(&mut self, item: u64, held: &[u64]);
}

/// What the bridge needs from the Edit engine.
pub trait EditSide {
    /// Imports `file` and puts it on the timeline; says where it went.
    fn import_and_place(&mut self, file: &Path) -> Result<Placed, String>;
}

/// A render as the Motion engine reports it.
#[derive(Clone, Debug, PartialEq)]
pub enum RenderState {
    /// Still rendering; the fraction done (0 to 1) when known.
    Running(Option<f32>),
    /// Finished; the file it wrote.
    Done(PathBuf),
    /// Failed or stopped, with the reason.
    Failed(String),
}

/// Where an imported composition went.
#[derive(Clone, Debug, PartialEq)]
pub enum Placed {
    /// On the open sequence, at the playhead.
    Timeline,
    /// In a new sequence made from the clip (no sequence was open).
    NewSequence,
    /// Imported into the project, but the timeline refused it (the reason is kept).
    BinOnly(String),
}

/// The bridge's state, shown in the toolbar.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Rendering { item: u64, comp: String, progress: Option<f32> },
    Sent { comp: String, placed: Placed },
    Failed(String),
}

impl Status {
    /// A short line for the toolbar, in Portuguese.
    pub fn label(&self) -> Option<String> {
        match self {
            Status::Idle => None,
            Status::Rendering { comp, progress: Some(p), .. } => Some(format!("Renderizando \u{201c}{comp}\u{201d}\u{2026} {:.0}%", p * 100.0)),
            Status::Rendering { comp, progress: None, .. } => Some(format!("Renderizando \u{201c}{comp}\u{201d}\u{2026}")),
            Status::Sent { comp, placed: Placed::Timeline } => Some(format!("\u{201c}{comp}\u{201d} entrou na timeline")),
            Status::Sent { comp, placed: Placed::NewSequence } => Some(format!("\u{201c}{comp}\u{201d} virou uma sequ\u{ea}ncia nova")),
            Status::Sent { comp, placed: Placed::BinOnly(_) } => Some(format!("\u{201c}{comp}\u{201d} foi pro projeto (sem timeline aberta)")),
            Status::Failed(why) => Some(format!("N\u{e3}o deu pra enviar: {why}")),
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self, Status::Rendering { .. })
    }
}

/// Sends compositions from the Motion floor to the Edit floor.
#[derive(Debug)]
pub struct Bridge {
    pub status: Status,
    render_dir: PathBuf,
    /// The render queue items held back while the bridge renders, queued again when it ends.
    held: Vec<u64>,
}

impl Bridge {
    pub fn new(render_dir: PathBuf) -> Self {
        Self { status: Status::Idle, render_dir, held: Vec::new() }
    }

    /// Starts sending the active composition. Does nothing while a send is running.
    pub fn send(&mut self, motion: &mut impl MotionSide, stamp: u64) {
        if self.status.is_busy() {
            return;
        }
        let Some(comp) = motion.active_comp_name() else {
            self.status = Status::Failed("abra uma composi\u{e7}\u{e3}o no Motion primeiro".into());
            return;
        };
        if let Err(e) = std::fs::create_dir_all(&self.render_dir) {
            self.status = Status::Failed(format!("a pasta de renders n\u{e3}o p\u{f4}de ser criada: {e}"));
            return;
        }
        let output = self.render_dir.join(format!("{}-{stamp}.mov", file_stem(&comp)));
        self.status = match motion.start_render(&output) {
            Ok((item, held)) => {
                self.held = held;
                Status::Rendering { item, comp, progress: Some(0.0) }
            }
            Err(e) => Status::Failed(e),
        };
    }

    /// Advances a running send; call it every frame. Returns true while it still needs frames.
    pub fn poll(&mut self, motion: &mut impl MotionSide, edit: &mut impl EditSide) -> bool {
        let Status::Rendering { item, comp, .. } = &self.status else {
            return false;
        };
        let (item, comp) = (*item, comp.clone());
        match motion.render_state(item) {
            RenderState::Running(progress) => {
                self.status = Status::Rendering { item, comp, progress };
                true
            }
            RenderState::Failed(why) => {
                motion.finish_render(item, &std::mem::take(&mut self.held));
                self.status = Status::Failed(why);
                false
            }
            RenderState::Done(file) => {
                motion.finish_render(item, &std::mem::take(&mut self.held));
                self.status = match edit.import_and_place(&file) {
                    Ok(placed) => Status::Sent { comp, placed },
                    Err(e) => Status::Failed(e),
                };
                false
            }
        }
    }
}

/// A file name from a composition name: letters, digits, spaces, `-` and `_` only.
pub fn file_stem(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' }).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() { "Composicao".to_string() } else { trimmed.chars().take(60).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeMotion {
        comp: Option<String>,
        started: Vec<PathBuf>,
        states: Vec<RenderState>,
        fail_start: bool,
        held: Vec<u64>,
        finished: Vec<(u64, Vec<u64>)>,
    }

    impl MotionSide for FakeMotion {
        fn active_comp_name(&self) -> Option<String> {
            self.comp.clone()
        }
        fn start_render(&mut self, output: &Path) -> Result<(u64, Vec<u64>), String> {
            if self.fail_start {
                return Err("sem composi\u{e7}\u{e3}o".into());
            }
            self.started.push(output.to_path_buf());
            Ok((7, self.held.clone()))
        }
        fn finish_render(&mut self, item: u64, held: &[u64]) {
            self.finished.push((item, held.to_vec()));
        }
        fn render_state(&mut self, item: u64) -> RenderState {
            assert_eq!(item, 7);
            self.states.remove(0)
        }
    }

    #[derive(Default)]
    struct FakeEdit {
        imported: Vec<PathBuf>,
        answer: Option<Result<Placed, String>>,
    }

    impl EditSide for FakeEdit {
        fn import_and_place(&mut self, file: &Path) -> Result<Placed, String> {
            self.imported.push(file.to_path_buf());
            self.answer.clone().unwrap_or(Ok(Placed::Timeline))
        }
    }

    fn bridge() -> Bridge {
        Bridge::new(std::env::temp_dir().join("lens-kinema-bridge-tests"))
    }

    #[test]
    fn sends_a_composition_to_the_timeline() {
        let mut b = bridge();
        let done = std::env::temp_dir().join("out.mov");
        let mut m = FakeMotion {
            comp: Some("Título: Abertura!".into()),
            states: vec![RenderState::Running(Some(0.5)), RenderState::Done(done.clone())],
            held: vec![3, 4],
            ..Default::default()
        };
        let mut e = FakeEdit::default();
        b.send(&mut m, 42);
        let out = &m.started[0];
        assert_eq!(out.file_name().unwrap().to_str().unwrap(), "Título_ Abertura_-42.mov");
        assert!(b.status.is_busy());
        assert!(b.poll(&mut m, &mut e));
        assert_eq!(b.status, Status::Rendering { item: 7, comp: "Título: Abertura!".into(), progress: Some(0.5) });
        assert!(m.finished.is_empty(), "the queue stays held while rendering");
        assert!(!b.poll(&mut m, &mut e));
        assert_eq!(m.finished, vec![(7, vec![3, 4])], "the held items are queued again");
        assert_eq!(e.imported, vec![done]);
        assert_eq!(b.status, Status::Sent { comp: "Título: Abertura!".into(), placed: Placed::Timeline });
        assert!(b.status.label().unwrap().contains("timeline"));
    }

    #[test]
    fn no_comp_open_says_so() {
        let mut b = bridge();
        let mut m = FakeMotion::default();
        b.send(&mut m, 1);
        assert!(matches!(b.status, Status::Failed(_)));
        assert!(m.started.is_empty());
    }

    #[test]
    fn a_second_send_waits_for_the_first() {
        let mut b = bridge();
        let mut m = FakeMotion { comp: Some("A".into()), ..Default::default() };
        b.send(&mut m, 1);
        b.send(&mut m, 2);
        assert_eq!(m.started.len(), 1);
    }

    #[test]
    fn render_and_import_failures_are_reported() {
        let mut b = bridge();
        let mut m = FakeMotion { comp: Some("A".into()), states: vec![RenderState::Failed("disco cheio".into())], held: vec![9], ..Default::default() };
        let mut e = FakeEdit::default();
        b.send(&mut m, 1);
        b.poll(&mut m, &mut e);
        assert_eq!(b.status, Status::Failed("disco cheio".into()));
        assert_eq!(m.finished, vec![(7, vec![9])], "a failed render gives the queue back too");
        assert!(e.imported.is_empty());

        let mut m = FakeMotion { comp: Some("A".into()), states: vec![RenderState::Done("x.mov".into())], ..Default::default() };
        let mut e = FakeEdit { answer: Some(Err("formato".into())), ..Default::default() };
        b.send(&mut m, 2);
        b.poll(&mut m, &mut e);
        assert_eq!(b.status, Status::Failed("formato".into()));

        let mut m = FakeMotion { comp: Some("A".into()), fail_start: true, ..Default::default() };
        b.send(&mut m, 3);
        assert!(matches!(b.status, Status::Failed(_)));
    }

    #[test]
    fn idle_poll_needs_no_frames() {
        let mut b = bridge();
        assert!(!b.poll(&mut FakeMotion::default(), &mut FakeEdit::default()));
        assert_eq!(b.status.label(), None);
    }

    #[test]
    fn file_stems_are_safe() {
        assert_eq!(file_stem("  "), "Composicao");
        assert_eq!(file_stem("a/b\\c"), "a_b_c");
        assert_eq!(file_stem(&"x".repeat(100)).len(), 60);
    }
}
