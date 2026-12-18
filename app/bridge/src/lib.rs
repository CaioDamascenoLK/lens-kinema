//! The bridge between the two floors: a composition made on the Motion floor lives as a clip on
//! the Edit floor's timeline.
//!
//! - **Live clip.** Each composition keeps one clip in the Edit project. Sending it again relinks
//!   that clip to the new render, so every place it is used on the timeline updates; nothing is
//!   imported twice.
//! - **Draft first.** A quick draft (lower resolution, draft quality, ProRes Proxy) lands on the
//!   timeline as soon as it is ready; the full-quality render follows and replaces it.
//! - **Where you want it.** A new clip goes into the open sequence, at the playhead, on the
//!   targeted track. With no sequence open it waits in the project; no sequence is made for you.
//! - **Edit in Motion.** Every file the bridge rendered remembers its composition
//!   ([`Bridge::comp_for_file`]), so Edit Original on that clip opens the composition in Motion.
//!
//! The steps go through two small traits so the logic is tested without a window or a GPU.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A composition on the Motion floor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comp {
    pub id: u64,
    pub name: String,
}

/// Which render of a send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// Lower resolution and draft quality, to see the clip on the timeline fast.
    Draft,
    /// Full resolution and best quality, replacing the draft.
    Final,
}

/// What the bridge needs from the Motion engine.
pub trait MotionSide {
    /// The active composition, if one is open.
    fn active_comp(&self) -> Option<Comp>;
    /// Adds `comp` to the render queue with `output` as its file and starts rendering it without
    /// waiting, holding back the other queued items so only this one renders. Returns the new
    /// item's id and the ids of the items held back.
    fn start_render(&mut self, comp: &Comp, output: &Path, pass: Pass) -> Result<(u64, Vec<u64>), String>;
    /// Where the render of `item` stands.
    fn render_state(&mut self, item: u64) -> RenderState;
    /// After the render: takes `item` out of the queue and queues the `held` items again.
    fn finish_render(&mut self, item: u64, held: &[u64]);
}

/// What the bridge needs from the Edit engine.
pub trait EditSide {
    /// Whether the project still has the clip item `item`.
    fn has_item(&self, item: u64) -> bool;
    /// Imports `file` into the project; returns its item.
    fn import(&mut self, file: &Path) -> Result<u64, String>;
    /// Puts `item` in the open sequence at the playhead, on the targeted tracks.
    fn place(&mut self, item: u64) -> Placed;
    /// Points `item` at `file`: every use of it on the timeline shows the new render.
    fn relink(&mut self, item: u64, file: &Path) -> Result<(), String>;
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

/// Where a composition's clip is now.
#[derive(Clone, Debug, PartialEq)]
pub enum Placed {
    /// Put on the open sequence, at the playhead.
    Timeline,
    /// Already on the timeline: its clip was updated in place.
    Updated,
    /// In the project only (no sequence open, or the timeline refused it: the reason is kept).
    ProjectOnly(String),
}

/// The bridge's state, shown in the toolbar.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    /// Rendering one pass of `comp`; `placed` is where the draft went, once it went.
    Rendering { item: u64, comp: String, pass: Pass, progress: Option<f32>, placed: Option<Placed> },
    Sent { comp: String, placed: Placed },
    Failed(String),
}

impl Status {
    /// A short line for the toolbar, in Portuguese.
    pub fn label(&self) -> Option<String> {
        let pct = |p: &Option<f32>| p.map(|p| format!(" {:.0}%", p * 100.0)).unwrap_or_default();
        match self {
            Status::Idle => None,
            Status::Rendering { comp, pass: Pass::Draft, progress, .. } => Some(format!("Rascunho de \u{201c}{comp}\u{201d}\u{2026}{}", pct(progress))),
            Status::Rendering { comp, pass: Pass::Final, progress, placed: Some(Placed::ProjectOnly(_)), .. } => {
                Some(format!("\u{201c}{comp}\u{201d} no projeto, finalizando qualidade\u{2026}{}", pct(progress)))
            }
            Status::Rendering { comp, pass: Pass::Final, progress, .. } => Some(format!("\u{201c}{comp}\u{201d} na timeline, finalizando qualidade\u{2026}{}", pct(progress))),
            Status::Sent { comp, placed: Placed::Timeline } => Some(format!("\u{201c}{comp}\u{201d} entrou na timeline")),
            Status::Sent { comp, placed: Placed::Updated } => Some(format!("\u{201c}{comp}\u{201d} atualizado na timeline")),
            Status::Sent { comp, placed: Placed::ProjectOnly(_) } => Some(format!("\u{201c}{comp}\u{201d} est\u{e1} no projeto: abra uma sequ\u{ea}ncia e arraste")),
            Status::Failed(why) => Some(format!("N\u{e3}o deu pra enviar: {why}")),
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self, Status::Rendering { .. })
    }
}

/// What the bridge remembers about a composition it sent.
#[derive(Clone, Debug, PartialEq)]
struct Link {
    comp: Comp,
    /// The composition's clip in the Edit project, once imported.
    item: Option<u64>,
    /// Renders so far; names each file so a new one never has to overwrite a file in use.
    version: u32,
}

/// A send in progress.
#[derive(Clone, Debug)]
struct Job {
    comp: Comp,
    pass: Pass,
    queue_item: u64,
    held: Vec<u64>,
    placed: Option<Placed>,
    draft_file: Option<PathBuf>,
}

/// Sends compositions from the Motion floor to the Edit floor and keeps their clips live.
#[derive(Debug)]
pub struct Bridge {
    pub status: Status,
    render_dir: PathBuf,
    links: HashMap<u64, Link>,
    /// Every file the bridge rendered, by path, with the composition it came from.
    files: HashMap<PathBuf, Comp>,
    job: Option<Job>,
}

impl Bridge {
    pub fn new(render_dir: PathBuf) -> Self {
        let mut bridge = Self { status: Status::Idle, render_dir, links: HashMap::new(), files: HashMap::new(), job: None };
        bridge.load_files();
        bridge
    }

    /// The composition a rendered file came from (Edit Original on a bridge clip).
    pub fn comp_for_file(&self, file: &Path) -> Option<Comp> {
        self.files.get(&normalize(file)).cloned()
    }

    /// Whether `file` is one of the bridge's renders.
    pub fn owns(&self, file: &Path) -> bool {
        is_under(&self.render_dir, file)
    }

    /// Starts sending the active composition. Does nothing while a send is running.
    pub fn send(&mut self, motion: &mut impl MotionSide) {
        if self.job.is_some() {
            return;
        }
        let Some(comp) = motion.active_comp() else {
            self.status = Status::Failed("abra uma composi\u{e7}\u{e3}o no Motion primeiro".into());
            return;
        };
        if let Err(e) = std::fs::create_dir_all(&self.render_dir) {
            self.status = Status::Failed(format!("a pasta de renders n\u{e3}o p\u{f4}de ser criada: {e}"));
            return;
        }
        let link = self.links.entry(comp.id).or_insert_with(|| Link { comp: comp.clone(), item: None, version: 0 });
        link.comp = comp.clone();
        link.version += 1;
        self.start_pass(motion, comp, Pass::Draft, None, None);
    }

    fn file_for(&self, comp: &Comp, pass: Pass) -> PathBuf {
        let version = self.links.get(&comp.id).map(|l| l.version).unwrap_or(1);
        let suffix = if pass == Pass::Draft { "-rascunho" } else { "" };
        self.render_dir.join(format!("{}-{}-v{version}{suffix}.mov", file_stem(&comp.name), comp.id))
    }

    fn start_pass(&mut self, motion: &mut impl MotionSide, comp: Comp, pass: Pass, placed: Option<Placed>, draft_file: Option<PathBuf>) {
        let output = self.file_for(&comp, pass);
        match motion.start_render(&comp, &output, pass) {
            Ok((queue_item, held)) => {
                self.status = Status::Rendering { item: queue_item, comp: comp.name.clone(), pass, progress: Some(0.0), placed: placed.clone() };
                self.job = Some(Job { comp, pass, queue_item, held, placed, draft_file });
            }
            Err(e) => {
                self.job = None;
                self.status = match placed {
                    // The draft is on the timeline already: say the full quality did not follow.
                    Some(_) => Status::Failed(format!("o rascunho ficou, mas a qualidade total falhou: {e}")),
                    None => Status::Failed(e),
                };
            }
        }
    }

    /// Advances a running send; call it every frame. Returns true while it still needs frames.
    pub fn poll(&mut self, motion: &mut impl MotionSide, edit: &mut impl EditSide) -> bool {
        let Some(job) = self.job.clone() else {
            return false;
        };
        match motion.render_state(job.queue_item) {
            RenderState::Running(progress) => {
                self.status = Status::Rendering { item: job.queue_item, comp: job.comp.name.clone(), pass: job.pass, progress, placed: job.placed.clone() };
                true
            }
            RenderState::Failed(why) => {
                motion.finish_render(job.queue_item, &job.held);
                self.job = None;
                self.status = match job.pass {
                    Pass::Draft => Status::Failed(why),
                    Pass::Final => Status::Failed(format!("o rascunho ficou, mas a qualidade total falhou: {why}")),
                };
                false
            }
            RenderState::Done(file) => {
                motion.finish_render(job.queue_item, &job.held);
                self.remember_file(&file, &job.comp);
                match job.pass {
                    Pass::Draft => match self.deliver(edit, &job.comp, &file) {
                        Ok(placed) => {
                            self.start_pass(motion, job.comp, Pass::Final, Some(placed), Some(file));
                            self.job.is_some()
                        }
                        Err(e) => {
                            self.job = None;
                            self.status = Status::Failed(e);
                            false
                        }
                    },
                    Pass::Final => {
                        self.job = None;
                        let item = self.links.get(&job.comp.id).and_then(|l| l.item);
                        let relinked = match item {
                            Some(item) => edit.relink(item, &file),
                            None => Err("o clipe sumiu do projeto".into()),
                        };
                        self.status = match relinked {
                            Ok(()) => {
                                if let Some(draft) = &job.draft_file {
                                    // Best effort: the Edit floor may still have it open.
                                    let _ = std::fs::remove_file(draft);
                                }
                                Status::Sent { comp: job.comp.name, placed: job.placed.unwrap_or(Placed::Updated) }
                            }
                            Err(e) => Status::Failed(format!("o rascunho ficou, mas a qualidade total n\u{e3}o entrou: {e}")),
                        };
                        false
                    }
                }
            }
        }
    }

    /// Puts the draft on the Edit floor: relinks the composition's clip if the project still has
    /// it, else imports it and places it.
    fn deliver(&mut self, edit: &mut impl EditSide, comp: &Comp, file: &Path) -> Result<Placed, String> {
        let existing = self.links.get(&comp.id).and_then(|l| l.item).filter(|i| edit.has_item(*i));
        if let Some(item) = existing {
            edit.relink(item, file)?;
            return Ok(Placed::Updated);
        }
        let item = edit.import(file)?;
        if let Some(link) = self.links.get_mut(&comp.id) {
            link.item = Some(item);
        }
        Ok(edit.place(item))
    }

    fn remember_file(&mut self, file: &Path, comp: &Comp) {
        self.files.insert(normalize(file), comp.clone());
        self.save_files();
    }

    fn index_path(&self) -> PathBuf {
        self.render_dir.join("composicoes.tsv")
    }

    /// Writes the file → composition index beside the renders, so Edit Original still finds the
    /// composition after a restart. One line per file: id, tab, name, tab, file name.
    fn save_files(&self) {
        let mut lines: Vec<String> = self
            .files
            .iter()
            .filter_map(|(path, comp)| {
                let name = path.file_name()?.to_str()?;
                Some(format!("{}\t{}\t{}", comp.id, comp.name.replace(['\t', '\n'], " "), name))
            })
            .collect();
        lines.sort();
        let _ = std::fs::write(self.index_path(), lines.join("\n"));
    }

    fn load_files(&mut self) {
        let Ok(text) = std::fs::read_to_string(self.index_path()) else { return };
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(id), Some(name), Some(file)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let Ok(id) = id.parse() else { continue };
            self.files.insert(normalize(&self.render_dir.join(file)), Comp { id, name: name.to_string() });
        }
    }
}

/// Whether `file` is inside `dir`, whatever the letter case or separator style.
pub fn is_under(dir: &Path, file: &Path) -> bool {
    normalize(file).starts_with(normalize(dir))
}

/// A path compared without regard to letter case or separator style (Windows paths).
fn normalize(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().replace('\\', "/").to_lowercase())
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
        comp: Option<Comp>,
        started: Vec<(PathBuf, Pass)>,
        /// What each render reports, in order; a missing entry means Done.
        states: Vec<RenderState>,
        fail_start: Option<Pass>,
        held: Vec<u64>,
        finished: Vec<(u64, Vec<u64>)>,
        next: u64,
    }

    impl MotionSide for FakeMotion {
        fn active_comp(&self) -> Option<Comp> {
            self.comp.clone()
        }
        fn start_render(&mut self, _: &Comp, output: &Path, pass: Pass) -> Result<(u64, Vec<u64>), String> {
            if self.fail_start == Some(pass) {
                return Err("sem espa\u{e7}o".into());
            }
            self.started.push((output.to_path_buf(), pass));
            self.next += 1;
            Ok((self.next, self.held.clone()))
        }
        fn render_state(&mut self, _: u64) -> RenderState {
            if self.states.is_empty() { RenderState::Done(self.started.last().unwrap().0.clone()) } else { self.states.remove(0) }
        }
        fn finish_render(&mut self, item: u64, held: &[u64]) {
            self.finished.push((item, held.to_vec()));
        }
    }

    #[derive(Default)]
    struct FakeEdit {
        items: Vec<u64>,
        imported: Vec<PathBuf>,
        relinked: Vec<(u64, PathBuf)>,
        placed: Vec<u64>,
        no_sequence: bool,
    }

    impl EditSide for FakeEdit {
        fn has_item(&self, item: u64) -> bool {
            self.items.contains(&item)
        }
        fn import(&mut self, file: &Path) -> Result<u64, String> {
            self.imported.push(file.to_path_buf());
            let id = 100 + self.items.len() as u64;
            self.items.push(id);
            Ok(id)
        }
        fn place(&mut self, item: u64) -> Placed {
            if self.no_sequence {
                return Placed::ProjectOnly("nenhuma sequ\u{ea}ncia aberta".into());
            }
            self.placed.push(item);
            Placed::Timeline
        }
        fn relink(&mut self, item: u64, file: &Path) -> Result<(), String> {
            self.relinked.push((item, file.to_path_buf()));
            Ok(())
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lens-kinema-bridge-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn comp() -> Comp {
        Comp { id: 7, name: "Título: Abertura!".into() }
    }

    fn run(b: &mut Bridge, m: &mut FakeMotion, e: &mut FakeEdit) {
        let mut guard = 0;
        while b.poll(m, e) {
            guard += 1;
            assert!(guard < 50, "the send never ended");
        }
    }

    #[test]
    fn a_first_send_places_the_draft_then_swaps_in_full_quality() {
        let mut b = Bridge::new(dir("first"));
        let mut m = FakeMotion { comp: Some(comp()), states: vec![RenderState::Running(Some(0.5))], held: vec![3], ..Default::default() };
        let mut e = FakeEdit::default();
        b.send(&mut m);
        assert!(b.status.is_busy());
        assert_eq!(m.started[0].1, Pass::Draft);
        assert!(m.started[0].0.ends_with("Título_ Abertura_-7-v1-rascunho.mov"));
        assert!(b.poll(&mut m, &mut e), "still rendering the draft");
        assert!(b.status.label().unwrap().contains("50%"));
        // draft done: imported and placed, the final render starts
        assert!(b.poll(&mut m, &mut e));
        assert_eq!(e.imported, vec![m.started[0].0.clone()]);
        assert_eq!(e.placed, vec![100]);
        assert!(matches!(&b.status, Status::Rendering { pass: Pass::Final, placed: Some(Placed::Timeline), .. }));
        assert!(b.status.label().unwrap().contains("na timeline"));
        run(&mut b, &mut m, &mut e);
        assert_eq!(m.started[1].1, Pass::Final);
        assert!(m.started[1].0.ends_with("Título_ Abertura_-7-v1.mov"));
        assert_eq!(e.relinked, vec![(100, m.started[1].0.clone())], "the clip now shows the full-quality file");
        assert_eq!(e.imported.len(), 1, "imported once");
        assert_eq!(m.finished, vec![(1, vec![3]), (2, vec![3])], "the queue is given back after each pass");
        assert_eq!(b.status, Status::Sent { comp: comp().name, placed: Placed::Timeline });
    }

    #[test]
    fn sending_again_updates_the_same_clip() {
        let mut b = Bridge::new(dir("again"));
        let mut m = FakeMotion { comp: Some(comp()), ..Default::default() };
        let mut e = FakeEdit::default();
        b.send(&mut m);
        run(&mut b, &mut m, &mut e);
        b.send(&mut m);
        run(&mut b, &mut m, &mut e);
        assert_eq!(e.imported.len(), 1, "no second import");
        assert_eq!(e.placed.len(), 1, "not placed twice");
        assert!(m.started[2].0.to_string_lossy().ends_with("-7-v2-rascunho.mov"), "each send writes new files: {:?}", m.started[2].0);
        assert_eq!(e.relinked.last().unwrap(), &(100, m.started[3].0.clone()));
        assert_eq!(b.status, Status::Sent { comp: comp().name, placed: Placed::Updated });
        assert!(b.status.label().unwrap().contains("atualizado"));
    }

    #[test]
    fn a_clip_deleted_from_the_project_is_imported_again() {
        let mut b = Bridge::new(dir("deleted"));
        let mut m = FakeMotion { comp: Some(comp()), ..Default::default() };
        let mut e = FakeEdit::default();
        b.send(&mut m);
        run(&mut b, &mut m, &mut e);
        e.items.clear();
        b.send(&mut m);
        run(&mut b, &mut m, &mut e);
        assert_eq!(e.imported.len(), 2);
        assert_eq!(e.placed.len(), 2);
    }

    #[test]
    fn with_no_sequence_open_the_clip_waits_in_the_project() {
        let mut b = Bridge::new(dir("nosequence"));
        let mut m = FakeMotion { comp: Some(comp()), ..Default::default() };
        let mut e = FakeEdit { no_sequence: true, ..Default::default() };
        b.send(&mut m);
        run(&mut b, &mut m, &mut e);
        assert_eq!(e.imported.len(), 1);
        assert!(e.placed.is_empty());
        assert!(matches!(b.status, Status::Sent { placed: Placed::ProjectOnly(_), .. }));
        assert!(b.status.label().unwrap().contains("abra uma sequ\u{ea}ncia"));
    }

    #[test]
    fn edit_original_finds_the_composition_even_after_a_restart() {
        let d = dir("index");
        let mut b = Bridge::new(d.clone());
        let mut m = FakeMotion { comp: Some(comp()), ..Default::default() };
        let mut e = FakeEdit::default();
        b.send(&mut m);
        run(&mut b, &mut m, &mut e);
        let final_file = m.started[1].0.clone();
        assert!(b.owns(&final_file));
        assert_eq!(b.comp_for_file(&final_file), Some(comp()));
        let windows_style = PathBuf::from(final_file.to_string_lossy().replace('/', "\\").to_uppercase());
        assert_eq!(b.comp_for_file(&windows_style), Some(comp()), "case and separators don't matter");
        let again = Bridge::new(d);
        assert_eq!(again.comp_for_file(&final_file), Some(comp()), "the index survives a restart");
        assert_eq!(again.comp_for_file(Path::new("/elsewhere/x.mov")), None);
    }

    #[test]
    fn failures_are_reported_and_the_draft_stays() {
        let mut b = Bridge::new(dir("fail"));
        let mut e = FakeEdit::default();
        let mut m = FakeMotion { comp: None, ..Default::default() };
        b.send(&mut m);
        assert!(matches!(b.status, Status::Failed(_)));

        let mut m = FakeMotion { comp: Some(comp()), states: vec![RenderState::Failed("disco cheio".into())], held: vec![9], ..Default::default() };
        b.send(&mut m);
        run(&mut b, &mut m, &mut e);
        assert_eq!(b.status, Status::Failed("disco cheio".into()));
        assert_eq!(m.finished, vec![(1, vec![9])]);
        assert!(e.imported.is_empty());

        let mut m = FakeMotion { comp: Some(comp()), fail_start: Some(Pass::Final), ..Default::default() };
        b.send(&mut m);
        run(&mut b, &mut m, &mut e);
        assert_eq!(e.placed.len(), 1, "the draft is on the timeline");
        assert!(matches!(&b.status, Status::Failed(why) if why.contains("rascunho ficou")));
    }

    #[test]
    fn a_second_send_waits_for_the_first() {
        let mut b = Bridge::new(dir("wait"));
        let mut m = FakeMotion { comp: Some(comp()), states: vec![RenderState::Running(None)], ..Default::default() };
        b.send(&mut m);
        b.send(&mut m);
        assert_eq!(m.started.len(), 1);
    }

    #[test]
    fn file_stems_are_safe() {
        assert_eq!(file_stem("  "), "Composicao");
        assert_eq!(file_stem("a/b\\c"), "a_b_c");
        assert_eq!(file_stem(&"x".repeat(100)).len(), 60);
    }
}
