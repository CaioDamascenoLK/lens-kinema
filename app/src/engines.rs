//! The bridge's two sides on the real engines: the Motion floor's session (compositions, render
//! queue) and the Edit floor's session (project, timeline).

use std::path::Path;

use kinema_fx_project::render_queue::RenderStatus;
use serde_json::{Value, json};

use kinema_bridge::{EditSide, MotionSide, Placed, RenderState};

/// The Motion floor's session, as the bridge sees it.
pub struct Motion<'a>(pub &'a mut kinema_fx_engine::Session);

/// The Edit floor's session, as the bridge sees it.
pub struct Edit<'a>(pub &'a mut kinema_film_engine::Session);

impl MotionSide for Motion<'_> {
    fn active_comp_name(&self) -> Option<String> {
        let id = self.0.active_comp_id()?;
        self.0.project.item(id).map(|item| item.name.clone())
    }

    fn start_render(&mut self, output: &Path) -> Result<(u64, Vec<u64>), String> {
        // Only this composition renders: the items the user had queued wait for it.
        let held: Vec<u64> = self.0.project.render_queue.iter().filter(|i| i.render && i.status == RenderStatus::Queued).map(|i| i.id).collect();
        if !held.is_empty() {
            self.0.execute("renderQueue.setRender", json!({"items": held, "render": false})).map_err(|e| e.to_string())?;
        }
        let added = self.0
            .execute("renderQueue.add", json!({"format": "prores", "output": output.to_string_lossy()}))
            .map_err(|e| e.to_string())?;
        let item = added.get("item").and_then(Value::as_u64).ok_or("a fila de render n\u{e3}o devolveu o item")?;
        if let Err(e) = self.0.execute("renderQueue.render", json!({"wait": false})) {
            self.finish_render(item, &held);
            return Err(e.to_string());
        }
        Ok((item, held))
    }

    fn finish_render(&mut self, item: u64, held: &[u64]) {
        if let Err(e) = self.0.execute("renderQueue.remove", json!({"items": [item]})) {
            log::warn!("bridge: render queue item {item} stays in the queue: {e}");
        }
        let still: Vec<u64> = held.iter().copied().filter(|id| self.0.project.render_queue.iter().any(|i| i.id == *id)).collect();
        if !still.is_empty()
            && let Err(e) = self.0.execute("renderQueue.setRender", json!({"items": still, "render": true}))
        {
            log::warn!("bridge: the held render queue items could not be queued again: {e}");
        }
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
                let progress = self.0
                    .execute("renderQueue.progress", json!({}))
                    .ok()
                    .and_then(|v| v.get("percent").and_then(Value::as_f64))
                    .map(|p| (p / 100.0).clamp(0.0, 1.0) as f32);
                RenderState::Running(progress)
            }
        }
    }
}

impl EditSide for Edit<'_> {
    fn import_and_place(&mut self, file: &Path) -> Result<Placed, String> {
        let imported = self.0.execute("file.import", json!({"paths": [file.to_string_lossy()]})).map_err(|e| e.to_string())?;
        let item = imported
            .get("items")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                let errors = imported.get("errors").map(Value::to_string).unwrap_or_default();
                format!("a importa\u{e7}\u{e3}o n\u{e3}o trouxe o clipe {errors}")
            })?;
        if self.0.active_sequence().is_none() {
            return self.0
                .execute("file.newSequenceFromClip", json!({"items": [item]}))
                .map(|_| Placed::NewSequence)
                .or_else(|e| Ok(Placed::BinOnly(e.to_string())));
        }
        Ok(match self.0.execute("timeline.place", json!({"item": item})) {
            Ok(_) => Placed::Timeline,
            Err(e) => Placed::BinOnly(e.to_string()),
        })
    }
}
