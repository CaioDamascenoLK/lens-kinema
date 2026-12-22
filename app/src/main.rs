//! Lens Kinema: editing (the Edit floor) and motion graphics (the Motion floor) in one window.
//!
//! The Edit floor runs the editing engine (film/, from FilmCraft) and the Motion floor runs the
//! compositing engine (fx/, from EffectCraft); see NOTICE and CREDITS.md. This file starts the
//! window, both engines and the bridge between them.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engines;

use kinema_bridge as bridge;
mod host;
mod shell;
mod theme;

use std::path::PathBuf;
use std::sync::Arc;

use craft::gpu::startup::{self, Mode};
use kinema_film_engine::Session as EditSession;
use kinema_film_engine::autosave::{AutosaveConfig, default_data_dir};
use kinema_film_ui_egui::FilmcraftApp;
use kinema_fx_ui_egui::EffectcraftApp;
use serde_json::json;

const APP_ID: &str = "com.caiodamasceno.lenskinema";
const APP_NAME: &str = "Lens Kinema";

fn main() -> eframe::Result {
    let _logger = craft::platform::logs::install(craft::platform::logs::LogNames::new("lens-kinema"));
    log::info!("{APP_NAME} {} ({} {})", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);

    if let Err(e) = kinema_film_ui_egui::os_window::set_display_version(env!("CARGO_PKG_VERSION").to_string()) {
        log::warn!("{e}");
    }

    // The editing engine's fonts (Inter, Noto Serif, JetBrains Mono) for titles and the UI.
    let fonts = craft::font_catalog::app::AppFonts { dirs: data_root().map(|d| vec![d.join("Fonts")]).unwrap_or_default(), ..Default::default() };
    kinema_film_ui_egui::framework::start_font_catalog(fonts);

    let mut options = native_options();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        startup::apply(setup, Mode::Default);
        let device_descriptor = setup.device_descriptor.clone();
        setup.device_descriptor = Arc::new(move |adapter| {
            let mut descriptor = device_descriptor(adapter);
            // The edit compositor's optional features (16-bit normalized textures for 10-bit video).
            descriptor.required_features |= kinema_film_gpu::optional_features(adapter);
            descriptor
        });
    }
    eframe::run_native(APP_NAME, options, Box::new(create))
}

/// Where Lens Kinema keeps its own files (fonts, renders sent between the floors).
fn data_root() -> Option<PathBuf> {
    default_data_dir().map(|d| d.parent().map(|p| p.join("Lens Kinema")).unwrap_or(d))
}

/// The window: the system draws the title bar, Lens Kinema draws the toolbar under it.
fn native_options() -> eframe::NativeOptions {
    let defaults = craft::behavior::placement::Defaults::new([1600.0, 980.0], [1000.0, 620.0]);
    let frame = craft::window::policy::decide_for_family(
        craft::window::Prefix::new("LENS_KINEMA"),
        craft::host::target::Backend::from_env(),
        craft::window::policy::TitleBarPref::System,
        craft::window::policy::CaptionFamily::Windows,
    );
    let spec = craft::ui::shell::app::AppSpec::new(APP_ID, APP_NAME, defaults).frame(frame).icon(include_bytes!("../assets/icon-256.png")).prefer_x11_for_drops();
    craft::ui::shell::app::native_options(&spec)
}

fn create(cc: &eframe::CreationContext<'_>) -> Result<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>> {
    let ctx = &cc.egui_ctx;

    // The UI runtime both engines' panels draw with (one runtime per window).
    let wake = ctx.clone();
    let (files_service, panels) = craft::dialogs::service::FileService::new(craft::host::Wake::new(move || wake.request_repaint()));
    let services = kinema_film_ui_egui::framework::HostServices {
        files: Arc::new(files_service),
        clipboard: craft::platform::clipboard::Clipboard::new(craft::platform::clipboard::SystemClipboard::new()),
    };
    let frame = craft::window::policy::decide_for_family(
        craft::window::Prefix::new("LENS_KINEMA"),
        craft::host::target::Backend::from_env(),
        craft::window::policy::TitleBarPref::System,
        craft::window::policy::CaptionFamily::Windows,
    );
    kinema_film_ui_egui::framework::install(ctx, APP_ID, services, frame).map_err(|e| format!("the UI runtime could not be installed: {e}"))?;
    // The Motion floor's runtime pieces; the window's runtime is already in place.
    if let Err(e) = kinema_fx_ui_egui::framework::install(ctx) {
        log::info!("motion floor: runtime already installed ({e})");
    }
    EffectcraftApp::install_ime_reset_hooks(ctx);

    let renders = data_root().unwrap_or_else(std::env::temp_dir).join("Renders do Motion");
    let (to_motion, edit_originals) = std::sync::mpsc::channel();
    let mut edit = edit_floor(cc, panels);
    // Edit Original on a clip the Motion floor rendered opens its composition there.
    let owned = renders.clone();
    edit.hooks.edit_original = Some(Box::new(move |path: &std::path::Path| {
        if !kinema_bridge::is_under(&owned, path) {
            return false;
        }
        to_motion.send(path.to_path_buf()).is_ok()
    }));
    let (motion, dialog_errors) = motion_floor(cc);
    Ok(Box::new(shell::KinemaApp::new(edit, motion, bridge::Bridge::new(renders), dialog_errors, edit_originals)))
}

/// The Edit floor: the editing engine with auto-save, audio out and the GPU compositor.
fn edit_floor(cc: &eframe::CreationContext<'_>, panels: craft::dialogs::service::FilePanels) -> FilmcraftApp {
    let mut session = EditSession::default();
    if let Some(dir) = data_root().map(|d| d.join("Edicao")) {
        if let Err(e) = session.start_autosave(AutosaveConfig::new(dir)) {
            log::warn!("auto-save and crash recovery unavailable: {e}");
        }
    }
    let mut app = FilmcraftApp::new(session, &cc.egui_ctx).with_file_panels(panels);
    // The upstream release feed would replace Lens Kinema with FilmCraft.
    app.disable_updates();
    if app.ui.mode == kinema_film_ui_egui::state::Mode::Home {
        app.ui.mode = kinema_film_ui_egui::state::Mode::Edit;
    }
    if let Some(rs) = cc.wgpu_render_state.clone() {
        app.set_wgpu(rs);
    }
    app.audio = Some(Box::new(host::edit_audio::CpalOut::new()));
    let document_rate = app.session.active_sequence().map(|q| q.settings.sample_rate);
    app.scrub_out = Some(Box::new(host::edit_audio::CpalScrubOut::new(&app.session.prefs.audio_hardware, document_rate)));
    app
}

/// The Motion floor: the compositing engine with its plug-ins, settings, audio and file dialogs.
fn motion_floor(cc: &eframe::CreationContext<'_>) -> (EffectcraftApp, shell::MotionDialogs) {
    let mut session = kinema_fx_host::session();
    session.check_footage_on_open = true;
    session.autosave.background = true;
    if let Some(dir) = kinema_fx_host::config_dir() {
        let plugins = dir.join(kinema_fx_engine::commands::PLUGINS_DIR);
        if plugins.is_dir() {
            let _ = session.execute("effect.plugins.load", json!({"folder": plugins.to_string_lossy()}));
            if let Err(e) = session.execute("library.loadInstalled", json!({})) {
                log::warn!("plug-in library: {e}");
            }
        }
        session.config = Some(Arc::new(kinema_fx_engine::config::DirConfig::new(dir)));
    }
    session.load_settings();
    let recovery = session.begin_recovery();
    let mut app = EffectcraftApp::new(session);
    // The upstream release feed would replace Lens Kinema with EffectCraft.
    app.disable_updates();
    let gpu_failures = kinema_fx_ui_egui::gpu_failure::GpuFailureBridge::new(&cc.egui_ctx);
    app.set_gpu_failure_bridge(gpu_failures);
    if let Some(r) = recovery {
        app.offer_recovery(r);
    }
    let dialog_errors = host::motion_dialogs::install_pickers(&mut app, &cc.egui_ctx);
    app.hooks.audio_device = Some(Box::new(host::motion_audio::open));
    app.hooks.audio_devices = Some(Box::new(host::motion_audio::devices));
    app.hooks.import_browser = true;
    // The window closes after a lost graphics device; say why and where unsaved work went.
    app.hooks.device_lost = Some(Box::new(|saved: Option<Result<String, String>>| {
        let saved = match saved {
            Some(Ok(path)) => format!("\n\nAs mudan\u{e7}as n\u{e3}o salvas foram guardadas em:\n{path}\n\nAbra o Lens Kinema de novo pra recuperar."),
            Some(Err(e)) => format!("\n\nN\u{e3}o deu pra guardar as mudan\u{e7}as n\u{e3}o salvas ({e})."),
            None => String::new(),
        };
        host::motion_dialogs::message("Lens Kinema: a placa de v\u{ed}deo parou", format!("O driver de v\u{ed}deo parou de responder e o Lens Kinema precisa fechar.{saved}"));
    }));
    let asked = install_async_dialogs(&mut app);
    (app, shell::MotionDialogs { errors: dialog_errors, asked })
}

/// macOS and Linux: the Motion floor's command dialogs open without blocking the frame and answer
/// later ([`host::motion_dialogs::show_asked`]). Windows keeps the blocking dialog, which pumps its
/// own messages.
fn install_async_dialogs(app: &mut EffectcraftApp) -> Option<std::sync::mpsc::Receiver<host::motion_dialogs::Asked>> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let (tx, rx) = std::sync::mpsc::channel::<host::motion_dialogs::Asked>();
        app.hooks.file_dialog_async = Some(Box::new(move |dialog, done| {
            if tx.send((dialog, done)).is_err() {
                log::error!("file dialog: the window is gone");
            }
        }));
        Some(rx)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = app;
        None
    }
}
