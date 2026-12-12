//! Loudmouth: a soundboard that talks through your microphone.
//!
//! Mixes your real microphone with sound clips and sends the result into a virtual audio cable
//! (VB-Audio "CABLE Input"). Discord, games and meeting apps then use "CABLE Output
//! (VB-Audio Virtual Cable)" as their microphone and hear both. Global hotkeys work while a game
//! has focus.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod config;
mod endpoints;
mod hotkeys;
mod keys;
mod library;
mod logger;
mod overlay;
mod platform;
mod player;
mod ui;

use std::path::PathBuf;

use config::Config;

/// Where the app keeps its sounds, settings and log: next to the program, like the Python
/// version, so both share the same `sounds` folder and `config.json`. `LOUDMOUTH_DIR` overrides it.
fn app_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("LOUDMOUTH_DIR") {
        return PathBuf::from(dir);
    }
    std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."))
}

/// Run with this flag, the program only makes sure it's in the Start menu, then exits.
const START_MENU_FLAG: &str = "--add-to-start-menu";

/// Keeps a Start menu shortcut pointing at this program, so Windows search finds it wherever the
/// program now lives. It runs as a separate copy of the program, so whatever happens inside the
/// Windows shell code can never take the running app down.
fn add_to_start_menu_in_background() {
    if !cfg!(windows) {
        return;
    }
    std::thread::spawn(|| {
        let status =
            std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(START_MENU_FLAG).status());
        match status.map(|s| s.code()) {
            Ok(Some(0)) => log::info!("added Loudmouth to the Start menu"),
            Ok(Some(3)) => {} // already there
            Ok(code) => log::warn!("couldn't add Loudmouth to the Start menu (code {code:?})"),
            Err(e) => log::warn!("couldn't add Loudmouth to the Start menu: {e}"),
        }
    });
}

fn main() -> eframe::Result {
    if std::env::args().any(|a| a == START_MENU_FLAG) {
        // just (re)create the Start menu shortcut and quit; the exit code says how it went
        std::process::exit(match platform::add_to_start_menu() {
            Ok(true) => 0,
            Ok(false) => 3,
            Err(e) => {
                eprintln!("couldn't add Loudmouth to the Start menu: {e}");
                1
            }
        });
    }
    if !platform::claim_single_instance() {
        return Ok(()); // the copy that's already running has been brought forward
    }
    let dir = app_dir();
    logger::init(&dir.join("loudmouth.log"));
    log::info!("Loudmouth {} starting in {}", env!("CARGO_PKG_VERSION"), dir.display());
    platform::set_app_id();
    platform::refresh_autostart();
    add_to_start_menu_in_background();

    let paths = ui::Paths { config: dir.join("config.json"), sounds: dir.join("sounds") };
    let cfg = Config::load(&paths.config);
    let minimized = std::env::args().any(|a| a == "--minimized");

    let scale = platform::system_scale();
    let (mut w, mut h, mut pos) = (1080.0, 860.0, None);
    if let Some(g) = cfg.window_geometry() {
        (w, h, pos) = (g.width / scale, g.height / scale, g.position.map(|(x, y)| (x / scale, y / scale)));
    }
    let icon = egui::IconData { rgba: ui::logo::logo_rgba(64), width: 64, height: 64 };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Loudmouth")
        .with_inner_size([w.max(800.0 / scale), h.max(640.0 / scale)])
        .with_min_inner_size([800.0 / scale, 640.0 / scale])
        .with_icon(icon)
        .with_drag_and_drop(true);
    if let Some((x, y)) = pos {
        viewport = viewport.with_position([x, y]);
    }
    let options = eframe::NativeOptions { viewport, persist_window: false, ..Default::default() };

    let (core, events) = player::Core::new(paths.sounds.clone());
    eframe::run_native(
        "Loudmouth",
        options,
        Box::new(move |cc| Ok(Box::new(ui::LoudmouthApp::new(cc, core, events, cfg, paths, minimized)))),
    )
}
