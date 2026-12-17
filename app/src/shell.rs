//! The Lens Kinema window: a macOS-style toolbar on top and two floors under it.
//!
//! - Edição (Edit floor): the editing engine's whole interface (timeline, monitors, color, audio).
//! - Motion (Motion floor): the motion engine's whole interface (compositions, layers, keyframes,
//!   effects, 3D).
//!
//! "Enviar pra Edição" renders the open composition and drops it on the timeline (see bridge.rs).

use std::sync::mpsc::Receiver;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{Color32, Margin, RichText};
use kinema_film_ui_egui::FilmcraftApp;
use kinema_fx_ui_egui::EffectcraftApp;

use crate::bridge::{Bridge, Status};
use crate::theme;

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
}

/// The Motion floor's native file dialogs: their errors (shown in its status line) and, on macOS
/// and Linux, the dialogs its commands asked for, opened outside the frame.
pub struct MotionDialogs {
    pub errors: Receiver<String>,
    pub asked: Option<Receiver<crate::host::motion_dialogs::Asked>>,
}

impl KinemaApp {
    pub fn new(edit: FilmcraftApp, motion: EffectcraftApp, bridge: Bridge, motion_dialogs: MotionDialogs) -> Self {
        Self { floor: Floor::Edit, edit, motion, bridge, notice: None, motion_dialogs }
    }

    fn switch(&mut self, floor: Floor) {
        if self.floor != floor {
            self.floor = floor;
            self.notice = None;
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        ui.painter().line_segment([rect.left_bottom(), rect.right_bottom()], egui::Stroke::new(1.0, theme::BAR_EDGE));

        // Left: the mark and the name.
        ui.horizontal_centered(|ui| {
            ui.add_space(6.0);
            let (logo_rect, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
            theme::logo(ui, logo_rect.center(), 11.0);
            ui.add_space(4.0);
            ui.label(RichText::new("Lens Kinema").size(14.0).strong().color(theme::LABEL));
            ui.label(RichText::new("by Lens").size(11.0).color(theme::LABEL_DIM));
        });

        // Center: the floor switch.
        let width = 2.0 * 96.0 + 4.0;
        let center = egui::Rect::from_center_size(rect.center(), egui::vec2(width, 26.0));
        let mut center_ui = ui.new_child(egui::UiBuilder::new().max_rect(center));
        let selected = if self.floor == Floor::Edit { 0 } else { 1 };
        if let Some(i) = theme::segmented(&mut center_ui, &["Edi\u{e7}\u{e3}o", "Motion"], selected, 96.0) {
            self.switch(if i == 0 { Floor::Edit } else { Floor::Motion });
        }

        // Right: the bridge.
        let right = egui::Rect::from_min_max(egui::pos2(center.right() + 16.0, rect.top()), rect.right_bottom() - egui::vec2(10.0, 0.0));
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::right_to_left(egui::Align::Center)));
        let ui = &mut right_ui;
        if self.floor == Floor::Motion {
            let busy = self.bridge.status.is_busy();
            let response = theme::pill_button(ui, "Enviar pra Edi\u{e7}\u{e3}o", !busy)
                .on_hover_text("Renderiza a composi\u{e7}\u{e3}o aberta e coloca na timeline, no ponto da agulha");
            if response.clicked() {
                let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default();
                self.bridge.send(&mut self.motion.session, stamp);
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
                if ui.link(RichText::new("Ver na Edi\u{e7}\u{e3}o").size(12.0).color(theme::ACCENT)).clicked() {
                    self.switch(Floor::Edit);
                }
            }
        }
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

impl eframe::App for KinemaApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        match self.floor {
            Floor::Edit => self.edit.raw_input_hook(ctx, raw_input),
            Floor::Motion => self.motion.raw_input_hook(ctx, raw_input),
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.guard_close(ctx);
        // The bridge keeps polling whichever floor shows: the render runs on the Motion engine's
        // workers, the import lands in the Edit project.
        if self.bridge.poll(&mut self.motion.session, &mut self.edit.session) {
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
