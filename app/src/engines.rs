//! The bridge's two sides on the real engines: the Motion floor's session (compositions, render
//! queue) and the Edit floor's session (project, timeline).

use std::path::Path;

use kinema_bridge::{Comp, EditSide, MotionSide, Pass, Placed, RenderState};
use kinema_fx_project::render_queue::RenderStatus;
use serde_json::{Value, json};

/// The Motion floor's session, as the bridge sees it.
pub struct Motion<'a>(pub &'a mut kinema_fx_engine::Session);

/// The Edit floor's session, as the bridge sees it.
pub struct Edit<'a>(pub &'a mut kinema_film_engine::Session);

impl MotionSide for Motion<'_> {
    fn active_comp(&self) -> Option<Comp> {
        let id = self.0.active_comp_id()?;
        self.0.project.item(id).map(|item| Comp { id: id.0, name: item.name.clone() })
    }

    fn start_render(&mut self, comp: &Comp, output: &Path, pass: Pass) -> Result<(u64, Vec<u64>), String> {
        // Only this composition renders: the items the user had queued wait for it.
        let held: Vec<u64> = self.0.project.render_queue.iter().filter(|i| i.render && i.status == RenderStatus::Queued).map(|i| i.id).collect();
        if !held.is_empty() {
            self.0.execute("renderQueue.setRender", json!({"items": held, "render": false})).map_err(|e| e.to_string())?;
        }
        // Always with its alpha (ProRes 4444 is the one that holds it): what is empty in the composition shows the video
        // under it.
        let mut params = json!({"comp": comp.id, "format": "prores", "output": output.to_string_lossy(), "channels": "rgba", "proresProfile": "4444"});
        match pass {
            // The size of the composition, as the clip's position and anchor are in its pixels: a smaller draft would
            // jump when the final file takes its place.
            Pass::Draft => {
                params["resolution"] = json!("full");
                params["quality"] = json!("draft");
            }
            Pass::Final => {
                params["resolution"] = json!("full");
                params["quality"] = json!("best");
            }
        }
        let added = match self.0.execute("renderQueue.add", params) {
            Ok(added) => added,
            Err(e) => {
                self.finish_render(u64::MAX, &held);
                return Err(e.to_string());
            }
        };
        let item = added.get("item").and_then(Value::as_u64).ok_or("a fila de render n\u{e3}o devolveu o item")?;
        if let Err(e) = self.0.execute("renderQueue.render", json!({"wait": false})) {
            self.finish_render(item, &held);
            return Err(e.to_string());
        }
        Ok((item, held))
    }

    fn render_state(&mut self, item: u64) -> RenderState {
        self.0.poll_render();
        let Some(it) = self.0.project.render_queue.iter().find(|i| i.id == item) else {
            return RenderState::Failed("o item saiu da fila de render".into());
        };
        match &it.status {
            RenderStatus::Done => match self.0.resolve_output(it) {
                Some(path) => RenderState::Done(path.into()),
                None => RenderState::Failed("o render terminou sem arquivo".into()),
            },
            RenderStatus::Failed(why) => RenderState::Failed(why.clone()),
            RenderStatus::UserStopped => RenderState::Failed("o render foi parado".into()),
            RenderStatus::Unqueued | RenderStatus::NeedsOutput => RenderState::Failed("o item n\u{e3}o est\u{e1} pronto pra renderizar".into()),
            RenderStatus::Queued | RenderStatus::Rendering => {
                let progress = self
                    .0
                    .execute("renderQueue.progress", json!({}))
                    .ok()
                    .and_then(|v| v.get("percent").and_then(Value::as_f64))
                    .map(|p| (p / 100.0).clamp(0.0, 1.0) as f32);
                RenderState::Running(progress)
            }
        }
    }

    fn finish_render(&mut self, item: u64, held: &[u64]) {
        if item != u64::MAX
            && let Err(e) = self.0.execute("renderQueue.remove", json!({"items": [item]}))
        {
            log::warn!("bridge: render queue item {item} stays in the queue: {e}");
        }
        let still: Vec<u64> = held.iter().copied().filter(|id| self.0.project.render_queue.iter().any(|i| i.id == *id)).collect();
        if !still.is_empty()
            && let Err(e) = self.0.execute("renderQueue.setRender", json!({"items": still, "render": true}))
        {
            log::warn!("bridge: the held render queue items could not be queued again: {e}");
        }
    }
}

impl EditSide for Edit<'_> {
    fn has_item(&self, item: u64) -> bool {
        self.0.project.item(kinema_film_engine::project::ItemId(item)).is_some()
    }

    fn import(&mut self, file: &Path) -> Result<u64, String> {
        let imported = self.0.execute("file.import", json!({"paths": [file.to_string_lossy()]})).map_err(|e| e.to_string())?;
        imported.get("items").and_then(Value::as_array).and_then(|items| items.first()).and_then(Value::as_u64).ok_or_else(|| {
            let errors = imported.get("errors").map(Value::to_string).unwrap_or_default();
            format!("a importa\u{e7}\u{e3}o n\u{e3}o trouxe o clipe {errors}")
        })
    }

    fn place(&mut self, item: u64) -> Placed {
        if self.0.active_sequence().is_none() {
            return Placed::ProjectOnly("nenhuma sequ\u{ea}ncia aberta".into());
        }
        // At the playhead, above everything that shows there: a composition is something put over the video, and what is
        // already on the timeline is never covered.
        let mut params = json!({"item": item});
        for (key, audio) in [("track", false), ("audioTrack", true)] {
            if let Some(track) = free_track(self.0, item, audio) {
                params[key] = track;
            }
        }
        match self.0.execute("timeline.place", params) {
            Ok(_) => Placed::Timeline,
            Err(e) => Placed::ProjectOnly(e.to_string()),
        }
    }

    fn relink(&mut self, item: u64, file: &Path) -> Result<(), String> {
        // `force`: a new render may be longer or shorter than the last one.
        self.0.execute("media.relink", json!({"item": item, "path": file.to_string_lossy(), "force": true})).map(|_| ()).map_err(|e| e.to_string())
    }
}

/// The track where `item` fits at the playhead with nothing under it on that track, nor (for picture) on one above:
/// its id, or `"new"` when every track is taken. `None` when the item has no such stream.
fn free_track(session: &kinema_film_engine::Session, item: u64, audio: bool) -> Option<Value> {
    let item = kinema_film_engine::project::ItemId(item);
    let (has_video, has_audio) = session.project.source_streams(item);
    if !(if audio { has_audio } else { has_video }) {
        return None;
    }
    let sequence = session.active_sequence()?;
    let start = session.playhead();
    let end = start + session.project.item(item)?.duration();
    let tracks = if audio { &sequence.audio_tracks } else { &sequence.video_tracks };
    let taken = |t: &kinema_film_engine::project::Track| t.items.iter().any(|i| i.start < end && i.end() > start);
    let first = if audio { 0 } else { tracks.iter().rposition(taken).map_or(0, |i| i + 1) };
    Some(tracks.iter().skip(first).find(|t| !t.locked && !taken(t)).map_or_else(|| json!("new"), |t| json!(t.id.0)))
}

/// Opens composition `comp` on the Motion floor: by id, or by name if the project was reopened.
pub fn open_comp(session: &mut kinema_fx_engine::Session, comp: &Comp) -> Result<(), String> {
    use kinema_fx_project::ItemId;
    let by_id = ItemId(comp.id);
    let id = if session.project.comp(by_id).is_some() {
        Some(by_id)
    } else {
        session.project.items.values().find(|i| i.name == comp.name && session.project.comp(i.id).is_some()).map(|i| i.id)
    };
    match id {
        Some(id) => {
            session.open_comp(id);
            Ok(())
        }
        None => Err(format!("a composi\u{e7}\u{e3}o \u{201c}{}\u{201d} n\u{e3}o est\u{e1} no projeto aberto do Motion", comp.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A composition goes over the video: no clip already on the timeline is cut or covered, and with every track
    /// taken it gets one of its own.
    #[test]
    fn a_composition_never_covers_a_clip() {
        let mut session = kinema_film_engine::Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        session.execute("playhead.set", json!({"seconds": 4.0})).unwrap();
        let clip = session.active_sequence().unwrap().video_tracks[0].items[0].item.0;
        let clips = |s: &kinema_film_engine::Session| {
            let q = s.active_sequence().unwrap();
            q.video_tracks.iter().chain(&q.audio_tracks).flat_map(|t| &t.items).map(|i| (i.id, i.start, i.end())).collect::<Vec<_>>()
        };
        for _ in 0..4 {
            let before = clips(&session);
            assert!(matches!(Edit(&mut session).place(clip), Placed::Timeline));
            let after = clips(&session);
            assert!(before.iter().all(|c| after.contains(c)), "nothing that was there changed");
            assert!(after.len() > before.len());
        }
    }
}
