#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window in release builds
//! rust-vp app shell (Claude B). Window + controls bar. Video comes from `rust-vp-player` (Claude A).
mod instance;
mod media;
mod media_keys;
mod online;
mod playlist;
mod settings;
#[cfg(windows)]
mod shell;
mod ui;
mod update;
mod window;

type Player = Result<rust_vp_player::Player, rust_vp_player::PlayerError>;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Files given on the command line (also what "Open with" passes) start playing at once.
    let (folders, mut files): (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) = std::env::args_os()
        .skip(1)
        .filter(|arg| !arg.to_string_lossy().starts_with('-')) // flags such as --help are not files
        .map(std::path::PathBuf::from)
        .filter(|path| path.exists()) // nothing to play for paths that do not exist
        .partition(|path| path.is_dir());
    files.extend(media::scan_folders(&folders));
    // One window only: if the program is already running, hand it the files and quit.
    let config = settings::config_file();
    let primary = match instance::claim(&files, config.as_deref().and_then(std::path::Path::parent)) {
        instance::Role::Forwarded => return Ok(()),
        instance::Role::Primary(primary) => primary,
    };
    // Read the settings once, before the window exists: they say where the window was last time.
    let loaded = config.as_deref().map(settings::load);
    let saved_window = loaded.as_ref().and_then(|l| l.settings.window.clone());
    let viewport = window::viewport(saved_window.as_ref());
    // 128 x 128 pixels, RGBA (made from assets/icon/rust-vp.png).
    let icon = egui::IconData {
        rgba: include_bytes!("../../../assets/icon/icon-128.rgba").to_vec(),
        width: 128,
        height: 128,
    };
    open_window(viewport, icon, move |ctx, player, media_keys| {
        ui::App::new(ctx, player, media_keys, files, config, loaded, primary)
    })
}

/// Windows: our own window. libmpv draws the video by itself there, so OpenGL, which takes far more
/// memory than everything else together, is not needed (see `shell`).
#[cfg(windows)]
fn open_window(
    viewport: egui::ViewportBuilder,
    icon: egui::IconData,
    make_app: impl FnOnce(&egui::Context, Player, Option<media_keys::MediaKeys>) -> ui::App + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = move |ctx: &egui::Context, window: &winit::window::Window| {
        let player = rust_vp_player::Player::for_window(ctx, window);
        make_app(ctx, player, media_keys::MediaKeys::new(window, ctx.clone()))
    };
    shell::run(viewport, icon, Box::new(start))
}

/// Elsewhere: eframe's window. The mpv render API draws through OpenGL, so the glow renderer is required.
#[cfg(not(windows))]
fn open_window(
    viewport: egui::ViewportBuilder,
    icon: egui::IconData,
    make_app: impl FnOnce(&egui::Context, Player, Option<media_keys::MediaKeys>) -> ui::App + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    struct InEframe(ui::App);

    impl eframe::App for InEframe {
        fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
            self.0.logic(ctx);
        }

        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            self.0.ui(ui);
        }

        fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
            self.0.on_exit();
        }
    }

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: viewport.with_icon(std::sync::Arc::new(icon)),
        ..Default::default()
    };
    let create = move |cc: &eframe::CreationContext<'_>| -> Result<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>> {
        let ctx = &cc.egui_ctx;
        let app = make_app(ctx, rust_vp_player::Player::new(cc), media_keys::MediaKeys::new(cc, ctx.clone()));
        Ok(Box::new(InEframe(app)))
    };
    Ok(eframe::run_native("rust-vp", options, Box::new(create))?)
}
