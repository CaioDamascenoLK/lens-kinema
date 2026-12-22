//! The composition panel: a composition of the Motion floor beside the Edit floor's timeline, with
//! its picture, its layers and the picked layer's text and transform. What it does runs on the
//! Motion engine's own commands, so the Motion floor shows the same composition, with the same
//! undo; sending it to the timeline is the bridge's.
//!
//! The panel is drawn with plain egui widgets: it stands next to the Edit floor, whose runtime
//! owns the window.

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use egui::{Color32, Rect, RichText, Sense, TextureHandle, Vec2, vec2};
use kinema_fx_engine::Session;
use kinema_fx_project::{ItemId, Layer, LayerId, LayerSource};
use kinema_fx_time::Tick;
use serde_json::{Value, json};

/// What the panel asks of the window around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Render the open composition and put it on, or update it in, the timeline.
    Send,
    /// Show the composition on the Motion floor.
    OpenMotion,
    Close,
}

/// The transform rows: the engine's property, its label, a pixel's drag, its unit and its range.
const ROWS: [(&str, &str, f64, &str, (f64, f64)); 4] = [
    ("position", "Posi\u{e7}\u{e3}o", 1.0, "", (-100_000.0, 100_000.0)),
    ("scale", "Escala", 0.5, "%", (-10_000.0, 10_000.0)),
    ("rotation", "Rota\u{e7}\u{e3}o", 0.5, "\u{b0}", (-36_000.0, 36_000.0)),
    ("opacity", "Opacidade", 0.5, "%", (0.0, 100.0)),
];

/// The longest side of the preview, in pixels.
const PREVIEW: u32 = 640;

type Picture = Option<(u32, u32, Vec<u8>)>;

/// What a preview shows: the same key draws the same picture.
type Key = (u64, u64, i64);

/// The panel's own state; the composition itself is the Motion session's.
#[derive(Default)]
pub struct CompPanel {
    picked: Option<LayerId>,
    texture: Option<TextureHandle>,
    shown: Option<Key>,
    job: Option<(Key, Receiver<Picture>)>,
    /// The text being typed, for the layer it is of: it is written to the project as it is typed.
    typing: Option<(LayerId, String)>,
    /// One of the panel's fields has the keyboard: the Edit floor must not take it as shortcuts.
    pub wants_keys: bool,
    /// Why the last thing asked was refused.
    problem: Option<String>,
}

impl CompPanel {
    fn run(&mut self, session: &mut Session, command: &str, params: Value) -> Option<Value> {
        match session.execute(command, params) {
            Ok(v) => {
                self.problem = None;
                Some(v)
            }
            Err(e) => {
                self.problem = Some(e.to_string());
                None
            }
        }
    }

    /// Draws the panel in `ui`; `busy` while a send renders.
    pub fn show(&mut self, ui: &mut egui::Ui, session: &mut Session, busy: bool) -> Vec<Ask> {
        let mut asks = Vec::new();
        self.header(ui, session, &mut asks);
        ui.separator();
        let Some(comp) = session.active_comp_id() else {
            ui.add_space(12.0);
            ui.label("Uma composi\u{e7}\u{e3}o junta textos, formas e v\u{ed}deos com anima\u{e7}\u{e3}o, e entra na timeline como um clipe.");
            ui.add_space(8.0);
            if ui.button("Nova composi\u{e7}\u{e3}o").clicked() {
                self.new_comp(session);
            }
            self.wants_keys = false;
            return asks;
        };
        self.preview(ui, session, comp);
        self.time(ui, session, comp);
        egui::Panel::bottom("kinema-comp-footer").resizable(false).show(ui, |ui| {
            ui.add_space(4.0);
            if let Some(why) = &self.problem {
                ui.colored_label(Color32::from_rgb(0xff, 0x9f, 0x0a), why);
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy, egui::Button::new(RichText::new("Colocar no v\u{ed}deo").strong())).on_hover_text("Renderiza e coloca na agulha; se ela j\u{e1} est\u{e1} na timeline, atualiza").clicked() {
                    asks.push(Ask::Send);
                }
                if ui.button("Abrir no Motion").on_hover_text("Efeitos, m\u{e1}scaras, 3D e curvas dessa composi\u{e7}\u{e3}o").clicked() {
                    asks.push(Ask::OpenMotion);
                }
            });
            ui.add_space(4.0);
        });
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            self.layers(ui, session, comp);
            ui.add_space(6.0);
            self.layer(ui, session, comp);
        });
        let ctx = ui.ctx();
        self.wants_keys = ctx.memory(|m| m.focused()).is_some_and(|id| self.owns(ctx, id));
        asks
    }

    /// Whether the focused widget is one of this panel's fields.
    fn owns(&self, ctx: &egui::Context, id: egui::Id) -> bool {
        ctx.data(|d| d.get_temp::<Vec<egui::Id>>(fields_id())).is_some_and(|ids| ids.contains(&id))
    }

    fn new_comp(&mut self, session: &mut Session) {
        let n = session.project.comps().count() + 1;
        self.run(session, "comp.new", json!({"name": format!("Composi\u{e7}\u{e3}o {n}"), "width": 1920, "height": 1080, "frameRate": 30, "duration": 5, "open": true}));
        self.picked = None;
    }

    fn header(&mut self, ui: &mut egui::Ui, session: &mut Session, asks: &mut Vec<Ask>) {
        let comps: Vec<(ItemId, String)> =
            session.project.comps().filter_map(|(id, _)| session.project.item(*id).map(|i| (*id, i.name.clone()))).collect();
        let open = session.active_comp_id();
        ui.horizontal(|ui| {
            let name = comps.iter().find(|(id, _)| Some(*id) == open).map_or("Nenhuma composi\u{e7}\u{e3}o", |(_, n)| n.as_str());
            egui::ComboBox::from_id_salt("kinema-comp-pick").selected_text(name).width(130.0).show_ui(ui, |ui| {
                for (id, name) in &comps {
                    if ui.selectable_label(Some(*id) == open, name).clicked() {
                        session.open_comp(*id);
                        self.picked = None;
                    }
                }
            });
            if ui.button("+").on_hover_text("Nova composi\u{e7}\u{e3}o").clicked() {
                self.new_comp(session);
            }
            // the panel has its own undo: Ctrl+Z is the timeline's
            if ui.add_enabled(!session.history.undo.is_empty(), egui::Button::new("Desfazer")).on_hover_text("Desfaz s\u{f3} na composi\u{e7}\u{e3}o").clicked() {
                self.run(session, "edit.undo", json!({}));
                self.typing = None;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("\u{d7}").on_hover_text("Fechar").clicked() {
                    asks.push(Ask::Close);
                }
            });
        });
    }

    /// The picture at the composition's time. Dragging on it moves the picked layer.
    fn preview(&mut self, ui: &mut egui::Ui, session: &mut Session, comp: ItemId) {
        let Some((w, h)) = session.project.comp(comp).map(|c| (c.width.max(1) as f32, c.height.max(1) as f32)) else { return };
        let width = ui.available_width();
        let height = (width * h / w).min(ui.available_height() * 0.45);
        let size = vec2(height * w / h, height);
        let (area, response) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
        let rect = Rect::from_center_size(area.center(), size);
        self.render(ui.ctx(), session, comp);
        ui.painter().rect_filled(rect, 2.0, Color32::BLACK);
        if let Some(t) = &self.texture {
            ui.painter().image(t.id(), rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        if response.dragged() && response.drag_delta() != Vec2::ZERO && let Some(id) = self.picked {
            let by = response.drag_delta() * (w / rect.width());
            if let Some([x, y]) = self.value(session, comp, id, "position") {
                let value = json!([x + f64::from(by.x), y + f64::from(by.y)]);
                self.run(session, "layer.setTransform", json!({"layers": [id.0], "prop": "position", "value": value, "merge": true}));
            }
        }
        if response.drag_stopped() {
            session.history.merge_key = None;
        }
    }

    /// Renders the picture off the interface's thread, one at a time, the newest next.
    fn render(&mut self, ctx: &egui::Context, session: &Session, comp: ItemId) {
        if let Some((key, answer)) = self.job.take() {
            match answer.try_recv() {
                Ok(picture) => {
                    if let Some((w, h, rgba)) = picture {
                        let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                        self.texture = Some(ctx.load_texture("kinema-comp-preview", image, egui::TextureOptions::LINEAR));
                    }
                    self.shown = Some(key);
                }
                Err(TryRecvError::Empty) => {
                    self.job = Some((key, answer));
                    ctx.request_repaint_after(Duration::from_millis(16));
                    return;
                }
                Err(TryRecvError::Disconnected) => self.shown = Some(key),
            }
        }
        let t = session.time_of(comp);
        let key = (session.revision, comp.0, t.0);
        if self.shown == Some(key) {
            return;
        }
        let Some(job) = session.thumbnail_job(comp, t, PREVIEW) else { return };
        let (tx, rx) = channel();
        let wake = ctx.clone();
        let started = std::thread::Builder::new().name("kinema-comp-preview".into()).spawn(move || {
            // the panel may have closed meanwhile
            let _ = tx.send(job());
            wake.request_repaint();
        });
        match started {
            Ok(_) => self.job = Some((key, rx)),
            Err(e) => log::warn!("composition preview: {e}"),
        }
    }

    fn time(&mut self, ui: &mut egui::Ui, session: &mut Session, comp: ItemId) {
        let Some(end) = session.project.comp(comp).map(|c| c.duration.seconds()) else { return };
        let mut t = session.time_of(comp).seconds();
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(60.0);
            if ui.add(egui::Slider::new(&mut t, 0.0..=end.max(0.01)).fixed_decimals(2).suffix(" s")).changed() {
                self.run(session, "time.set", json!({"time": t}));
            }
        });
    }

    fn layers(&mut self, ui: &mut egui::Ui, session: &mut Session, comp: ItemId) {
        let rows: Vec<(LayerId, String, bool)> =
            session.project.comp(comp).map(|c| c.layers.iter().map(|l| (l.id, l.name.clone(), l.switches.video)).collect()).unwrap_or_default();
        if self.picked.is_none_or(|p| !rows.iter().any(|r| r.0 == p)) {
            self.picked = rows.first().map(|r| r.0);
        }
        ui.strong("Camadas");
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("+ Texto").clicked()
                && let Some(v) = self.run(session, "layer.newText", json!({"text": "Seu texto", "size": 120}))
            {
                self.picked = v.get("layer").and_then(Value::as_u64).map(LayerId).or(self.picked);
            }
            if ui.small_button("+ Cor").clicked()
                && let Some(v) = self.run(session, "layer.newSolid", json!({"color": "#1c1c1e"}))
            {
                self.picked = v.get("layer").and_then(Value::as_u64).map(LayerId).or(self.picked);
            }
            if let Some(id) = self.picked {
                if ui.small_button("Frente").on_hover_text("Trazer pra frente").clicked() {
                    self.run(session, "layer.arrange", json!({"layers": [id.0], "to": "forward"}));
                }
                if ui.small_button("Tr\u{e1}s").on_hover_text("Mandar pra tr\u{e1}s").clicked() {
                    self.run(session, "layer.arrange", json!({"layers": [id.0], "to": "backward"}));
                }
                if ui.small_button("Excluir").clicked() {
                    self.run(session, "edit.clear", json!({"layers": [id.0]}));
                }
            }
        });
        for (id, name, mut video) in rows {
            ui.horizontal(|ui| {
                if ui.checkbox(&mut video, "").on_hover_text("Mostrar ou esconder").changed() {
                    self.run(session, "layer.setSwitch", json!({"layers": [id.0], "switch": "video", "value": video}));
                }
                if ui.selectable_label(self.picked == Some(id), name).clicked() {
                    self.picked = Some(id);
                }
            });
        }
    }

    fn find<'s>(&self, session: &'s Session, comp: ItemId, id: LayerId) -> Option<&'s Layer> {
        session.project.comp(comp)?.layer(id)
    }

    /// The first two components of a transform property now.
    fn value(&self, session: &Session, comp: ItemId, id: LayerId, prop: &str) -> Option<[f64; 2]> {
        let l = self.find(session, comp, id)?;
        let v = l.transform()?.get(prop)?.value_at(l.layer_time(session.time_of(comp))).components();
        Some([*v.first()?, v.get(1).copied().unwrap_or(0.0)])
    }

    /// The picked layer's text and transform.
    fn layer(&mut self, ui: &mut egui::Ui, session: &mut Session, comp: ItemId) {
        let Some(id) = self.picked else { return };
        let Some(l) = self.find(session, comp, id) else { return };
        let at = l.layer_time(session.time_of(comp));
        let mut fields = Vec::new();
        if matches!(l.source, LayerSource::Text) {
            let now = l.props.prop("text/sourceText").and_then(|p| p.value_at(at).as_text().map(|d| d.text.clone())).unwrap_or_default();
            // the field keeps what is typed while it has the keyboard; else it shows the project's
            let mut text = match &self.typing {
                Some((of, text)) if *of == id => text.clone(),
                _ => now.clone(),
            };
            let field = ui.add(egui::TextEdit::multiline(&mut text).desired_rows(2).desired_width(f32::INFINITY));
            fields.push(field.id);
            if field.changed() {
                self.run(session, "layer.setText", json!({"layer": id.0, "text": text, "merge": true}));
            }
            self.typing = field.has_focus().then_some((id, text));
            if field.lost_focus() {
                session.history.merge_key = None;
            }
        }
        egui::Grid::new("kinema-comp-transform").num_columns(3).spacing([8.0, 6.0]).show(ui, |ui| {
            for (prop, label, speed, unit, (low, high)) in ROWS {
                let Some([mut x, mut y]) = self.value(session, comp, id, prop) else { continue };
                let keyed = self.find(session, comp, id).and_then(|l| l.transform()?.get(prop)).is_some_and(|p| !p.keys.is_empty());
                ui.label(label);
                let mut changed = false;
                let mut done = false;
                ui.horizontal(|ui| {
                    let two = prop == "position";
                    for v in if two { vec![&mut x, &mut y] } else { vec![&mut x] } {
                        let r = ui.add(egui::DragValue::new(v).speed(speed).range(low..=high).suffix(unit).max_decimals(1));
                        fields.push(r.id);
                        changed |= r.changed();
                        done |= r.drag_stopped() || r.lost_focus();
                    }
                });
                if changed {
                    // a scale here is uniform, as its one number says
                    let value = match prop {
                        "position" => json!([x, y]),
                        "scale" => json!([x, x]),
                        _ => json!(x),
                    };
                    self.run(session, "layer.setTransform", json!({"layers": [id.0], "prop": prop, "value": value, "merge": true}));
                }
                if done {
                    session.history.merge_key = None;
                }
                let tip = if keyed {
                    "P\u{f5}e ou tira um keyframe nesse tempo"
                } else {
                    "Come\u{e7}a a animar: mude o tempo e o valor pra criar o pr\u{f3}ximo keyframe"
                };
                if diamond(ui, keyed, &format!("Keyframe de {label}")).on_hover_text(tip).clicked() {
                    let command = if keyed { "prop.toggleKey" } else { "prop.toggleAnimation" };
                    self.run(session, command, json!({"layer": id.0, "path": format!("transform/{prop}")}));
                }
                ui.end_row();
            }
        });
        ui.data_mut(|d| d.insert_temp(fields_id(), fields));
    }
}

/// A keyframe button, drawn: no font has to have the sign.
fn diamond(ui: &mut egui::Ui, filled: bool, name: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(20.0, 18.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, filled, name));
    let ink = if filled { Color32::from_rgb(0x40, 0x9c, 0xff) } else { ui.style().interact(&response).fg_stroke.color };
    let (c, r) = (rect.center(), 5.0);
    let points = vec![c - vec2(0.0, r), c + vec2(r, 0.0), c + vec2(0.0, r), c - vec2(r, 0.0)];
    ui.painter().add(egui::Shape::convex_polygon(points, if filled { ink } else { Color32::TRANSPARENT }, egui::Stroke::new(1.5, ink)));
    response
}

fn fields_id() -> egui::Id {
    egui::Id::unique("kinema-comp-fields")
}

/// Moves the open composition to `seconds`, where the timeline's playhead is on its clip.
pub fn go_to(session: &mut Session, seconds: f64) {
    let Some(comp) = session.active_comp_id() else { return };
    let end = session.project.comp(comp).map_or(Tick::ZERO, |c| c.duration);
    let t = Tick::from_seconds_f64(seconds.max(0.0)).min(end);
    if t != session.time_of(comp)
        && let Err(e) = session.execute("time.set", json!({"time": t.seconds()}))
    {
        log::warn!("composition panel: {e}");
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::*;

    struct App {
        panel: CompPanel,
        session: Session,
        asks: Vec<Ask>,
    }

    fn harness() -> Harness<'static, App> {
        let shots = std::env::var_os("SHOTS").is_some();
        let app = App { panel: CompPanel::default(), session: Session::new(), asks: Vec::new() };
        let builder = Harness::builder().with_size(vec2(340.0, 760.0)).with_accessibility_check(false);
        let builder = if shots { builder.wgpu() } else { builder };
        builder.build_ui_state(
            |ui, app: &mut App| {
                let asks = app.panel.show(ui, &mut app.session, false);
                app.asks.extend(asks);
            },
            app,
        )
    }

    fn click(h: &mut Harness<'static, App>, label: &str) {
        h.get_by_label(label).click();
        h.run_ok();
    }

    #[test]
    fn a_title_is_made_moved_animated_and_sent_without_leaving() {
        let mut h = harness();
        click(&mut h, "Nova composi\u{e7}\u{e3}o");
        let comp = h.state().session.active_comp_id().expect("it opens");
        click(&mut h, "+ Texto");
        let id = h.state().panel.picked.expect("the new layer is picked");
        let layer = |h: &Harness<'static, App>| h.state().session.project.comp(comp).unwrap().layer(id).unwrap().clone();
        assert!(matches!(layer(&h).source, LayerSource::Text));
        click(&mut h, "Keyframe de Posi\u{e7}\u{e3}o");
        let keys = |h: &Harness<'static, App>| layer(h).transform().unwrap().get("position").unwrap().keys.len();
        assert_eq!(keys(&h), 1);
        go_to(&mut h.state_mut().session, 1.0);
        h.state_mut().session.execute("layer.setTransform", json!({"layers": [id.0], "prop": "position", "value": [100, 200]})).unwrap();
        h.run_ok();
        assert_eq!(keys(&h), 2, "a new value at another time is a new keyframe");
        if let Some(dir) = std::env::var_os("SHOTS") {
            for _ in 0..50 {
                std::thread::sleep(Duration::from_millis(20));
                h.run_ok();
            }
            h.render().unwrap().save(std::path::Path::new(&dir).join("comp.png")).unwrap();
        }
        click(&mut h, "Colocar no v\u{ed}deo");
        click(&mut h, "Abrir no Motion");
        assert_eq!(h.state().asks, [Ask::Send, Ask::OpenMotion]);
        click(&mut h, "Excluir");
        assert!(h.state().session.project.comp(comp).unwrap().layers.is_empty());
        click(&mut h, "Desfazer");
        assert_eq!(h.state().session.project.comp(comp).unwrap().layers.len(), 1);
        assert_eq!(h.state().panel.problem, None);
    }

    #[test]
    fn typing_goes_to_the_layer_and_keeps_the_keyboard() {
        let mut h = harness();
        click(&mut h, "Nova composi\u{e7}\u{e3}o");
        click(&mut h, "+ Texto");
        assert!(!h.state().panel.wants_keys);
        let field = h.get_by_role(egui::accesskit::Role::MultilineTextInput);
        field.focus();
        h.run_ok();
        h.get_by_role(egui::accesskit::Role::MultilineTextInput).type_text("Oi ");
        h.run_ok();
        assert!(h.state().panel.wants_keys, "the timeline must not take the letters as shortcuts");
        let s = &h.state().session;
        let l = &s.active_comp().unwrap().layers[0];
        let text = l.props.prop("text/sourceText").unwrap().value_at(Tick::ZERO).as_text().unwrap().text.clone();
        assert!(text.contains("Oi "), "{text}");
    }

    #[test]
    fn the_preview_follows_the_time_and_the_edits() {
        let mut h = harness();
        click(&mut h, "Nova composi\u{e7}\u{e3}o");
        let wait = |h: &mut Harness<'static, App>| {
            for _ in 0..400 {
                h.run_ok();
                let s = &h.state().session;
                let now = s.active_comp_id().map(|c| (s.revision, c.0, s.time_of(c).0));
                if h.state().panel.shown == now {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("no picture");
        };
        wait(&mut h);
        assert!(h.state().panel.texture.is_some());
        click(&mut h, "+ Texto");
        wait(&mut h);
        go_to(&mut h.state_mut().session, 2.0);
        wait(&mut h);
    }
}
