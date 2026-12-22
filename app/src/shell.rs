//! The Lens Kinema window: a macOS-style toolbar on top and two floors under it.
//!
//! - Edição (Edit floor): the editing engine's whole interface (timeline, monitors, color, audio).
//! - Motion (Motion floor): the motion engine's whole interface (compositions, layers, keyframes,
//!   effects, 3D).
//!
//! "Enviar pra Edição" renders the open composition and drops it on the timeline (see bridge.rs).

use std::sync::mpsc::Receiver;
use std::time::Duration;

use egui::{Color32, Margin, RichText};
use kinema_film_ui_egui::FilmcraftApp;
use kinema_fx_ui_egui::EffectcraftApp;

use kinema_bridge::{Bridge, Status};
use kinema_comp::{Ask, CompPanel};
use crate::theme;

/// A tab of the toolbar: an edit workspace (its name in the editing engine) or, with none, the
/// Motion floor.
struct Tab {
    label: &'static str,
    workspace: Option<&'static str>,
    tip: &'static str,
}

/// Room left free at the toolbar's right end, where the runtime puts its caption-button hit test.
const CAPTION_RESERVE: f32 = 180.0;

const TABS: [Tab; 7] = [
    Tab { label: "Edi\u{e7}\u{e3}o", workspace: Some("Editing"), tip: "Cortar e montar: fonte, programa, projeto e timeline" },
    Tab { label: "Montagem", workspace: Some("Assembly"), tip: "Organizar o material bruto, com o projeto em destaque" },
    Tab { label: "Cor", workspace: Some("Color"), tip: "Corre\u{e7}\u{e3}o e grading de cor, com os scopes" },
    Tab { label: "Efeitos", workspace: Some("Effects"), tip: "Efeitos e transi\u{e7}\u{f5}es nos clipes" },
    Tab { label: "\u{c1}udio", workspace: Some("Audio"), tip: "Mixer, som essencial e trilhas de \u{e1}udio" },
    Tab { label: "Gr\u{e1}ficos", workspace: Some("Captions and Graphics"), tip: "T\u{ed}tulos, legendas e gr\u{e1}ficos" },
    Tab { label: "Motion", workspace: None, tip: "Composi\u{e7}\u{f5}es, camadas, keyframes, efeitos e 3D" },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Floor {
    Edit,
    Motion,
}

pub struct KinemaApp {
    floor: Floor,
    edit: FilmcraftApp,
    motion: EffectcraftApp,
    bridge: Bridge,
    /// A one-line message under the floor switch (e.g. why the window did not close).
    notice: Option<String>,
    motion_dialogs: MotionDialogs,
    /// The composition panel beside the timeline, while it is open.
    comp: Option<CompPanel>,
    /// The timeline clip whose composition the panel opened, and the playhead it went to.
    followed: Option<(u64, i64)>,
    /// Bridge renders the Edit floor's Edit Original asked to open: their compositions open here.
    edit_originals: Receiver<std::path::PathBuf>,
}

/// The Motion floor's native file dialogs: their errors (shown in its status line) and, on macOS
/// and Linux, the dialogs its commands asked for, opened outside the frame.
pub struct MotionDialogs {
    pub errors: Receiver<String>,
    pub asked: Option<Receiver<crate::host::motion_dialogs::Asked>>,
}

impl KinemaApp {
    pub fn new(edit: FilmcraftApp, motion: EffectcraftApp, bridge: Bridge, motion_dialogs: MotionDialogs, edit_originals: Receiver<std::path::PathBuf>) -> Self {
        Self { floor: Floor::Edit, edit, motion, bridge, notice: None, motion_dialogs, comp: None, followed: None, edit_originals }
    }

    fn switch(&mut self, floor: Floor) {
        if self.floor != floor {
            self.floor = floor;
            self.notice = None;
            if floor == Floor::Motion {
                self.motion.set_framework_host(motion_host());
            }
        }
    }

    /// The tab that shows: Motion on the Motion floor, else the edit workspace in use (none for a
    /// workspace of the user's own).
    fn selected_tab(&self) -> Option<usize> {
        match self.floor {
            Floor::Motion => TABS.iter().position(|t| t.workspace.is_none()),
            Floor::Edit => TABS.iter().position(|t| t.workspace == Some(self.edit.ui.workspace.as_str())),
        }
    }

    fn open_tab(&mut self, i: usize) {
        match TABS[i].workspace {
            None => self.switch(Floor::Motion),
            Some(name) => {
                self.switch(Floor::Edit);
                if self.edit.ui.workspace != name {
                    self.edit.set_workspace(name);
                }
            }
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        ui.painter().line_segment([rect.left_bottom(), rect.right_bottom()], egui::Stroke::new(1.0, theme::BAR_EDGE));

        // Left: the mark and the name.
        let brand = ui
            .horizontal_centered(|ui| {
                ui.add_space(6.0);
                let (logo_rect, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                theme::logo(ui, logo_rect.center(), 11.0);
                ui.add_space(4.0);
                ui.label(RichText::new("Lens Kinema").size(14.0).strong().color(theme::LABEL));
            })
            .response
            .rect;

        // Centre: the workspace tabs, Premiere style; Motion is one of them, in the lens purple.
        let segments: Vec<theme::Segment<'_>> = TABS
            .iter()
            .map(|tab| theme::Segment {
                label: tab.label,
                tint: if tab.workspace.is_some() { theme::ACCENT } else { theme::LENS_PURPLE },
                gap_before: if tab.workspace.is_none() { 8.0 } else { 0.0 },
                tooltip: tab.tip,
            })
            .collect();
        let width = theme::segmented_width(ui, &segments);
        let centre_x = rect.center().x.max(brand.right() + 16.0 + width / 2.0);
        let center = egui::Rect::from_center_size(egui::pos2(centre_x, rect.center().y), egui::vec2(width, 26.0));
        let mut center_ui = ui.new_child(egui::UiBuilder::new().max_rect(center));
        if let Some(i) = theme::segmented(&mut center_ui, &segments, self.selected_tab()) {
            self.open_tab(i);
        }

        // Right: the bridge.
        // The UI runtime hit-tests the window's top-right corner as caption buttons (minimize,
        // maximize, close) on Windows, even under the system title bar: a click there never
        // reaches the bar. The bridge's controls stay clear of it.
        let right = egui::Rect::from_min_max(egui::pos2(center.right() + 16.0, rect.top()), rect.right_bottom() - egui::vec2(CAPTION_RESERVE, 0.0));
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::right_to_left(egui::Align::Center)));
        let ui = &mut right_ui;
        if self.floor == Floor::Motion {
            let busy = self.bridge.status.is_busy();
            let response = theme::pill_button(ui, "Enviar pra Edi\u{e7}\u{e3}o", !busy)
                .on_hover_text("Renderiza a composi\u{e7}\u{e3}o aberta e coloca na timeline, no ponto da agulha");
            if response.clicked() {
                self.bridge.send(&mut crate::engines::Motion(&mut self.motion.session));
            }
            ui.add_space(10.0);
        } else {
            let open = self.comp.is_some();
            let color = if open { theme::LENS_PURPLE } else { theme::LABEL_DIM };
            if theme::text_button(ui, "Composi\u{e7}\u{e3}o", color)
                .on_hover_text("Mexer numa composi\u{e7}\u{e3}o do Motion do lado da timeline")
                .clicked()
            {
                self.comp = (!open).then(CompPanel::default);
                self.followed = None;
            }
            ui.add_space(10.0);
        }
        if let Some(text) = self.notice.clone() {
            theme::status_line(ui, &text, theme::DANGER);
        } else if let Some(text) = self.bridge.status.label() {
            let color = match &self.bridge.status {
                Status::Rendering { .. } => theme::ACCENT,
                Status::Sent { .. } => theme::SUCCESS,
                Status::Failed(_) => theme::DANGER,
                Status::Idle => Color32::GRAY,
            };
            theme::status_line(ui, &text, color);
            if matches!(self.bridge.status, Status::Sent { .. }) && self.floor == Floor::Motion {
                ui.add_space(6.0);
                if theme::text_button(ui, "Ver na Edi\u{e7}\u{e3}o", theme::ACCENT).clicked() {
                    self.switch(Floor::Edit);
                }
            }
        }
    }

    /// Edit Original on a Motion clip: open its composition on the Motion floor.
    fn open_edit_originals(&mut self) {
        while let Ok(path) = self.edit_originals.try_recv() {
            let opened = match self.bridge.comp_for_file(&path) {
                Some(comp) => crate::engines::open_comp(&mut self.motion.session, &comp),
                None => Err("esse clipe veio do Motion, mas a composi\u{e7}\u{e3}o dele n\u{e3}o foi encontrada".into()),
            };
            match opened {
                Ok(()) => self.switch(Floor::Motion),
                Err(why) => self.notice = Some(why),
            }
        }
    }

    /// The composition panel shows the composition of the Motion clip picked on the timeline, at the
    /// moment under the playhead.
    fn follow_timeline(&mut self) {
        let session = &self.edit.session;
        let playhead = session.playhead();
        let clip = session.active_sequence().and_then(|q| {
            session.state.selection.iter().find_map(|c| {
                let (_, it) = q.find_item(*c)?;
                let kinema_film_engine::project::MediaRef::File { path } = &session.project.item(it.item)?.as_media()?.media else { return None };
                Some((c.0, self.bridge.comp_for_file(std::path::Path::new(path))?, it.source_time_at(playhead).seconds(), it.start <= playhead && playhead < it.end()))
            })
        });
        let Some((clip, comp, seconds, under)) = clip else {
            self.followed = None;
            return;
        };
        let was = self.followed;
        if was == Some((clip, playhead.0)) {
            return;
        }
        self.followed = Some((clip, playhead.0));
        if was.is_none_or(|(c, _)| c != clip)
            && let Err(why) = crate::engines::open_comp(&mut self.motion.session, &comp)
        {
            self.notice = Some(why);
            return;
        }
        if under {
            kinema_comp::go_to(&mut self.motion.session, seconds);
        }
    }

    /// The composition panel in its column at the right of `room`; returns what is left for the
    /// Edit floor.
    fn comp_column(&mut self, ui: &mut egui::Ui, room: egui::Rect) -> egui::Rect {
        if self.comp.is_none() {
            return room;
        }
        self.follow_timeline();
        let Some(panel) = self.comp.as_mut() else { return room };
        let width = COMP_WIDTH.min(room.width() * 0.4);
        let column = egui::Rect::from_min_max(egui::pos2(room.right() - width, room.top()), room.max);
        ui.painter().rect_filled(column, 0.0, theme::BAR_BG);
        ui.painter().line_segment([column.left_top(), column.left_bottom()], egui::Stroke::new(1.0, theme::BAR_EDGE));
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(column.shrink(10.0)).id_salt("kinema-comp"));
        inner.set_clip_rect(column);
        let busy = self.bridge.status.is_busy();
        let mut to_motion = false;
        for ask in panel.show(&mut inner, &mut self.motion.session, busy) {
            match ask {
                Ask::Send => self.bridge.send(&mut crate::engines::Motion(&mut self.motion.session)),
                Ask::OpenMotion => to_motion = true,
                Ask::Close => self.comp = None,
            }
        }
        if to_motion {
            self.switch(Floor::Motion);
        }
        egui::Rect::from_min_max(room.min, egui::pos2(column.left(), room.bottom()))
    }

    fn panel_types(&self) -> bool {
        self.floor == Floor::Edit && self.comp.as_ref().is_some_and(|p| p.wants_keys)
    }

    /// The window is closing while the floor that is not showing has unsaved compositions: show it
    /// so its own "save changes?" question runs, instead of losing the work.
    fn guard_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.floor == Floor::Edit && self.motion.session.is_dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.floor = Floor::Motion;
            self.notice = Some("Tem composi\u{e7}\u{e3}o sem salvar no Motion: salve e feche de novo".into());
        }
    }
}

/// The Motion floor's framework words (Cancel, Search, a graph's buttons) in the Edit floor's language, from its
/// catalogs: the Motion floor has none for them.
fn motion_host() -> std::sync::Arc<craft::host::Host> {
    use kinema_film_ui_egui::i18n;
    let app = craft::host::AppInfo { id: "effectcraft", name: "Lens Kinema", version: env!("CARGO_PKG_VERSION") };
    let icon = include_bytes!("../assets/icon-256.png");
    std::sync::Arc::new(craft::host::Host::builder(app).icon_png(icon).i18n(std::sync::Arc::clone(&i18n::I18N)).lang(i18n::lang()).build())
}

/// The width of the composition panel, in points.
const COMP_WIDTH: f32 = 340.0;

/// Whether an event is the keyboard's.
fn is_typing(e: &egui::Event) -> bool {
    use egui::Event;
    matches!(e, Event::Key { .. } | Event::Text(_) | Event::Paste(_) | Event::Copy | Event::Cut | Event::Ime(_))
}

impl eframe::App for KinemaApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        match self.floor {
            // What is typed in the composition panel is not the timeline's: the Edit floor's runtime
            // reads its shortcuts here.
            Floor::Edit if self.panel_types() => {
                let (typed, rest) = std::mem::take(&mut raw_input.events).into_iter().partition(is_typing);
                raw_input.events = rest;
                self.edit.raw_input_hook(ctx, raw_input);
                // the runtime reads keys from egui's own input too, so what they fired is dropped here
                self.edit.drop_fired_keys();
                raw_input.events.extend::<Vec<egui::Event>>(typed);
            }
            Floor::Edit => self.edit.raw_input_hook(ctx, raw_input),
            Floor::Motion => self.motion.raw_input_hook(ctx, raw_input),
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.guard_close(ctx);
        self.open_edit_originals();
        // The bridge keeps polling whichever floor shows: the render runs on the Motion engine's
        // workers, the import lands in the Edit project.
        if self.bridge.poll(&mut crate::engines::Motion(&mut self.motion.session), &mut crate::engines::Edit(&mut self.edit.session)) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        while let Ok(e) = self.motion_dialogs.errors.try_recv() {
            self.motion.ui.status = e;
        }
        match self.floor {
            Floor::Edit => self.edit.logic(ctx, frame),
            Floor::Motion => {
                self.motion.logic(ctx, frame);
                if let Some(asked) = &self.motion_dialogs.asked {
                    crate::host::motion_dialogs::show_asked(asked, frame, ctx);
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        egui::Panel::top("kinema-toolbar")
            .exact_size(theme::BAR_HEIGHT)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::BAR_BG).inner_margin(Margin::symmetric(8, 0)))
            .show(ui, |ui| self.toolbar(ui));
        // The floors lay themselves out over their Ui's whole `max_rect`, so each gets a child
        // that holds only the room under the toolbar; otherwise they paint over it.
        let mut room = ui.available_rect_before_wrap();
        if self.floor == Floor::Edit {
            room = self.comp_column(ui, room);
            if self.panel_types() {
                // the panel has read its keys; nobody else does
                ui.ctx().input_mut(|i| i.events.retain(|e| !is_typing(e)));
            }
        }
        let mut floor_ui = ui.new_child(egui::UiBuilder::new().max_rect(room));
        let ui = &mut floor_ui;
        match self.floor {
            Floor::Edit => self.edit.ui(ui, frame),
            Floor::Motion => {
                self.motion.ui(ui, frame);
                if let Some(asked) = &self.motion_dialogs.asked {
                    crate::host::motion_dialogs::show_asked(asked, frame, ui.ctx());
                }
            }
        }
    }

    fn on_exit(&mut self) {
        self.edit.on_exit();
        self.motion.on_exit();
    }
}
