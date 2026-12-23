#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window in release builds
//! rust-vp app shell (Claude B). Window + controls bar. Video comes from `rust-vp-player` (Claude A).
mod instance;
mod media;
mod media_keys;
mod online;
mod playlist;
mod settings;
mod ui;
mod update;
mod window;

fn main() -> eframe::Result {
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
    let options = eframe::NativeOptions {
        // The mpv render API draws through OpenGL, so the glow renderer is required.
        renderer: eframe::Renderer::Glow,
        viewport: window::viewport(saved_window.as_ref()).with_icon(std::sync::Arc::new(eframe::egui::IconData {
            // 128 x 128 pixels, RGBA (made from assets/icon/rust-vp.png).
            rgba: include_bytes!("../../../assets/icon/icon-128.rgba").to_vec(),
            width: 128,
            height: 128,
        })),
        ..Default::default()
    };
    eframe::run_native(
        "rust-vp",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(cc, files, config, loaded, primary)))),
    )
}
