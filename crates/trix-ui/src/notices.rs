//! Passes on to the webview what `trix-client` says about the recorder.

use std::path::Path;

use tauri::{AppHandle, Emitter as _, Manager as _};
use trix_client::daemon::Notice;

/// Tells the webview, after giving it access to the clips folder if the notice
/// names one: it asks for the pictures in there as soon as it hears.
pub fn pass_on(app: &AppHandle, notice: Notice) {
    if let Some(dir) = clips_folder(&notice) {
        grant_clip_dir(app, dir);
    }
    let _ = match notice {
        Notice::Connected { status, .. } => app.emit("trix-connected", status),
        Notice::Disconnected => app.emit("trix-disconnected", ()),
        // One channel for every event; the frontend switches on `event`. A
        // Tauri event per protocol event would mean a listener to register for
        // each, and a silent miss whenever the daemon grows one.
        Notice::Event(event) => app.emit("trix-event", event),
    };
}

/// The clips folder a notice names, if it names one.
///
/// `status` does on connect. Every later change rides on `config_changed`, which
/// goes to every client for every accepted `config.set`, whoever sent it. That
/// matters: going by this window's own `config.set` calls missed the tray's
/// "Change clips folder…", and an open window then kept asking for pictures in a
/// folder it had never been given, until the daemon restarted.
fn clips_folder(notice: &Notice) -> Option<&str> {
    match notice {
        Notice::Connected { status, .. } => status.get("clip_dir")?.as_str(),
        Notice::Event(event) if event.event == "config_changed" => {
            event.data.get("clip_dir_resolved")?.as_str()
        }
        _ => None,
    }
}

/// Lets the webview load `<dir>\*.mp4` and `*.jpg` through `asset:`.
///
/// Opened here rather than in `tauri.conf.json` because `clip_dir` is a config
/// key the user can change at any time; a static scope would be a guess that
/// goes stale the first time they do.
///
/// Non-recursive: the library is flat by design (spec §5.1), and the folder is
/// one the user chose, so it may well have unrelated subtrees under it that the
/// webview has no business reading. `Screenshots` is the one it needs, hence the
/// second grant: without it every thumbnail in that tab is a broken image with
/// nothing logged and nothing on screen to say why.
fn grant_clip_dir(app: &AppHandle, dir: &str) {
    let scope = app.asset_protocol_scope();
    let _ = scope.allow_directory(dir, false);
    let _ = scope.allow_directory(Path::new(dir).join("Screenshots"), false);
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use trix_client::peer::Peer;

    use super::*;

    fn connected(status: Value) -> Notice {
        Notice::Connected { status, peer: Peer { pid: 0, exe: None } }
    }

    fn event(line: Value) -> Notice {
        Notice::Event(serde_json::from_value(line).expect("an event as the daemon sends it"))
    }

    #[test]
    fn the_clips_folder_comes_from_the_first_status() {
        let status = json!({ "armed": false, "clip_dir": r"D:\Clips" });
        assert_eq!(clips_folder(&connected(status)), Some(r"D:\Clips"));
        assert_eq!(
            clips_folder(&connected(Value::Null)),
            None,
            "a recorder that could not give a status names no folder"
        );
    }

    /// `clip_dir` is empty for everyone who never changed it, and an empty path
    /// is not the folder the clips are in.
    #[test]
    fn a_changed_folder_is_the_resolved_one() {
        let changed = event(json!({
            "event": "config_changed",
            "data": { "clip_dir": "", "clip_dir_resolved": r"C:\Users\x\Videos\Trix" },
        }));
        assert_eq!(clips_folder(&changed), Some(r"C:\Users\x\Videos\Trix"));
    }

    #[test]
    fn nothing_else_opens_a_folder() {
        assert_eq!(clips_folder(&Notice::Disconnected), None);
        let saved = event(json!({
            "event": "clip_saved",
            "data": { "clip_dir_resolved": r"C:\elsewhere" },
        }));
        assert_eq!(clips_folder(&saved), None);
    }
}
