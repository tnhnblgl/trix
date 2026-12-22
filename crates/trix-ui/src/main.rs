//! `trix-ui`: the Trix desktop app.
//!
//! Its Rust half is a window and nothing else. Finding the recorder, talking to
//! it and updating Trix are `trix-client`'s; this crate passes the webview's
//! questions on to it, and its answers back. Every capability this app has —
//! arming, clipping, listing, deleting, settings — arrives over the control
//! socket, because spec §3.2 forbids this crate from depending on `trix-core`.
//! That rule is not stylistic: it is the only thing that keeps the protocol
//! honest enough for a UI somebody else writes to be a first-class client.

// No console window behind the app in release. Debug keeps one, because
// `tracing`-style eprintln debugging of the socket is the whole reason to run
// a debug build.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod notices;
mod update;

use tauri::Manager as _;
use trix_client::daemon::Supervisor;

fn main() {
    tauri::Builder::default()
        // Single instance first, before anything expensive: the second copy's
        // whole job is to hand focus to the first and exit. The tray's "Open
        // Trix" (Task 11) runs the exe unconditionally, so this is what makes
        // clicking it twice raise one window instead of opening two.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .setup(|app| {
            // Before the window, and before the supervisor: this deletes the
            // previous build's binaries, which nothing holds open now that this
            // process is the new one — and it is also the only thing that puts
            // back a `trix-daemon.exe` an interrupted update left renamed away.
            // Starting the supervisor first would hand it a moment where that
            // binary is genuinely missing, and a spawn failure for a file that
            // would have existed had these two lines been the other way round.
            trix_client::update::clean_up_after_update();
            let handle = app.handle().clone();
            app.manage(Supervisor::start(move |notice| notices::pass_on(&handle, notice)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::trix_call,
            commands::start_daemon,
            commands::daemon_connected,
            update::update_check,
            update::update_install,
            update::update_current_version,
            update::update_open_releases_page,
        ])
        .run(tauri::generate_context!())
        .expect("the Tauri runtime failed to start");
}
