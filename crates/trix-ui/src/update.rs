//! The updater, as four commands for the webview.
//!
//! Everything that decides anything is in [`trix_client::update`]. What is left
//! here is getting it off the main thread and passing its progress on as
//! `trix-update` events.

use std::sync::Arc;

use tauri::{AppHandle, Emitter as _, State};
use trix_client::daemon::Supervisor;
use trix_client::update::{self, Release, UpdateState};

fn emit(app: &AppHandle, state: UpdateState) {
    let _ = app.emit("trix-update", state);
}

#[tauri::command]
pub fn update_current_version() -> String {
    update::current_version().to_string()
}

/// Opens a Trix releases page in the user's own browser.
///
/// This exists because `<a target="_blank">` does nothing at all in a Tauri
/// window. The webview refuses to open a second window, and with no opener
/// permission in `capabilities/default.json` there is nowhere else for the
/// click to go — so both links in the update banner were dead. That was
/// survivable while the updater worked. It stopped being survivable in 0.5.2,
/// when GitHub's redirect change broke the download: the banner told people to
/// download by hand and then ignored them when they tried.
#[tauri::command]
pub fn update_open_releases_page(url: String) -> Result<(), String> {
    update::open_releases_page(&url)
}

#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<Option<Release>, String> {
    let worker = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        update::check_for_update(&|state| emit(&worker, state))
    })
    .await
    // A task that could not be joined reported nothing of its own, and may never
    // have run at all -- so the banner would sit on "Checking…", or on whatever
    // preceded it, for as long as the window is open.
    .unwrap_or_else(|e| {
        let message = format!("the update check could not be scheduled: {e}");
        // The check's own rule: never over an install.
        if !update::install_in_progress() {
            emit(&app, UpdateState::Failed { message: message.clone() });
        }
        Err(message)
    })
}

/// Comes back only if the install failed. After one that worked the process
/// ends here, and `trix.exe` starts the new build.
#[tauri::command]
pub async fn update_install(
    app: AppHandle,
    supervisor: State<'_, Arc<Supervisor>>,
    release: Release,
) -> Result<(), String> {
    let supervisor = Arc::clone(&supervisor);
    let worker = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        update::install(&supervisor, &release, &|state| emit(&worker, state))?;
        worker.exit(0);
        Ok(())
    })
    .await
    // Reported for the same reason as above, and it matters more here: without
    // it the progress bar would sit exactly where it stopped, with no
    // explanation beside it.
    .unwrap_or_else(|e| {
        let message = format!("the update could not be scheduled: {e}");
        emit(&app, UpdateState::Failed { message: message.clone() });
        Err(message)
    })
}
