//! "Copy diagnostic info": what goes into a bug report.
//!
//! Made to be pasted in public, so it is built from a list of things that may go
//! in. A setting that is added later stays out until somebody puts it on the
//! list. No folder and no name of a person is on it.

use std::fmt::Write as _;

use serde_json::Value;

/// The settings that say something about a recording.
///
/// Not on the list, with the reason: `clip_dir` and `clip_sound_path` are
/// folders and usually hold the user's name, and `mic_device` is an id that only
/// means something on that PC. Whether the last two are set is told instead. The
/// same goes for the Discord channel, whose address is as good as a password.
const SETTINGS: [&str; 18] = [
    "replay_seconds",
    "fps",
    "bitrate_kbps",
    "max_bitrate_kbps",
    "rate_control",
    "capture_method",
    "gpu_priority",
    "monitor_index",
    "system_volume",
    "mic_volume",
    "clip_hotkey",
    "screenshot_hotkey",
    "hotkey_mode",
    "clip_sound",
    "screenshot_sound",
    "max_library_gb",
    "auto_arm",
    "autostart",
];

/// The same, for what is told only as "default" or "changed".
const PRIVATE: [(&str, &str); 3] =
    [("clip_dir", "clips folder"), ("clip_sound_path", "sound file"), ("mic_device", "microphone")];

/// What the recorder answered to each of these, `Null` where it did not.
#[derive(Debug, Default)]
pub struct Answers {
    pub status: Value,
    pub config: Value,
    pub monitors: Value,
    pub encoders: Value,
    pub share: Value,
}

pub fn text(version: &str, windows: &str, answers: &Answers) -> String {
    let mut out = format!("Trix {version}\n{windows}\n");
    // Writing to a `String` cannot fail.
    let _ = writeln!(out, "State: {}", state(&answers.status));
    if let Some(encoder) = answers.status.get("encoder").and_then(Value::as_str) {
        let _ = writeln!(out, "Encoder in use: {encoder}");
    }
    list(&mut out, "Monitors", answers.monitors.get("monitors"), monitor);
    list(&mut out, "Encoders", answers.encoders.get("encoders"), encoder);

    out.push_str("Settings:\n");
    for key in SETTINGS {
        if let Some(value) = answers.config.get(key).and_then(plain) {
            let _ = writeln!(out, "- {key} = {value}");
        }
    }
    for (key, name) in PRIVATE {
        if let Some(value) = answers.config.get(key).and_then(Value::as_str) {
            let _ =
                writeln!(out, "- {name}: {}", if value.is_empty() { "default" } else { "changed" });
        }
    }
    if let Some(channel) = answers.share.get("channel") {
        let _ =
            writeln!(out, "- Discord channel: {}", if channel.is_null() { "none" } else { "set" });
    }
    if let Some(level) = answers.share.get("boost_level").and_then(plain) {
        let _ = writeln!(out, "- server boost level = {level}");
    }
    out
}

fn state(status: &Value) -> String {
    let Some(state) = status.get("state").and_then(Value::as_str) else {
        return "unknown".to_string();
    };
    let problem = status.get("problem");
    let field = |key| problem.and_then(|problem| problem.get(key)).and_then(Value::as_str);
    let Some(reason) = field("reason") else {
        return state.to_string();
    };
    match field("message").filter(|message| !names_a_path(message)) {
        Some(message) => format!("{state} ({reason}: {message})"),
        None => format!("{state} ({reason})"),
    }
}

/// The recorder's messages are written for the person in front of it and may
/// name the folder it could not write to.
fn names_a_path(message: &str) -> bool {
    message.contains('\\') || message.contains(":/")
}

fn list(out: &mut String, title: &str, entries: Option<&Value>, line: fn(&Value) -> String) {
    let _ = writeln!(out, "{title}:");
    match entries.and_then(Value::as_array) {
        Some(entries) if !entries.is_empty() => {
            for entry in entries {
                let _ = writeln!(out, "- {}", line(entry));
            }
        }
        Some(_) => out.push_str("- none\n"),
        None => out.push_str("- unknown\n"),
    }
}

fn monitor(entry: &Value) -> String {
    let number = |key: &str| entry.get(key).and_then(Value::as_i64).unwrap_or_default();
    let text = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or("?");
    format!(
        "{}: {}x{} at {},{} on {}",
        number("index"),
        number("width"),
        number("height"),
        number("left"),
        number("top"),
        text("adapter"),
    )
}

fn encoder(entry: &Value) -> String {
    let text = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or("?");
    let hardware = entry.get("hardware").and_then(Value::as_bool) == Some(true);
    format!(
        "{} ({}, {})",
        text("name"),
        text("codec"),
        if hardware { "hardware" } else { "software" }
    )
}

/// A value on one line. Objects and lists have no business in a setting.
fn plain(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Bool(_) | Value::Number(_) => Some(value.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answers() -> Answers {
        Answers {
            status: json!({ "state": "ready", "problem": null, "encoder": "NVENC" }),
            config: json!({
                "fps": 60,
                "rate_control": "vbr",
                "clip_dir": r"C:\Users\somebody\Videos",
                "clip_dir_resolved": r"C:\Users\somebody\Videos",
                "clip_sound_path": "",
                "mic_device": "{0.0.1.00000000}.{a-guid}",
                "webhook": "https://example.com/secret",
            }),
            monitors: json!({ "monitors": [
                { "index": 0, "name": "x", "width": 1920, "height": 1200, "left": 0, "top": 0,
                  "adapter": "RTX 5060" },
            ]}),
            encoders: json!({ "encoders": [
                { "name": "NVENC", "codec": "H.264", "hardware": true },
            ]}),
            share: json!({ "available": true, "channel": null, "boost_level": 2, "jobs": [] }),
        }
    }

    #[test]
    fn it_says_what_a_bug_report_needs() {
        let text = text("2.0.0", "Windows 11, build 26300.1", &answers());
        let expected = "Trix 2.0.0\n\
                        Windows 11, build 26300.1\n\
                        State: ready\n\
                        Encoder in use: NVENC\n\
                        Monitors:\n\
                        - 0: 1920x1200 at 0,0 on RTX 5060\n\
                        Encoders:\n\
                        - NVENC (H.264, hardware)\n\
                        Settings:\n\
                        - fps = 60\n\
                        - rate_control = vbr\n\
                        - clips folder: changed\n\
                        - sound file: default\n\
                        - microphone: changed\n\
                        - Discord channel: none\n\
                        - server boost level = 2\n";
        assert_eq!(text, expected);
    }

    /// People paste this into a public issue.
    #[test]
    fn nothing_private_is_in_it() {
        let mut answers = answers();
        answers.status = json!({
            "state": "not_recording",
            "clip_dir": r"C:\Users\somebody\Videos",
            "problem": {
                "reason": "clip_dir",
                "message": r"C:\Users\somebody\Videos is read-only",
            },
        });
        answers.share = json!({
            "channel": { "name": "somebody's clips" },
            "address": "https://discord.com/api/webhooks/1/secret",
            "jobs": [{ "clip_id": "20261220_135000", "stage": "waiting" }],
        });
        let text = text("2.0.0", "Windows 11", &answers);
        assert!(text.contains("State: not_recording (clip_dir)\n"), "{text}");
        assert!(text.contains("- Discord channel: set\n"), "{text}");
        for secret in ["somebody", "Users", "webhook", "example.com", "guid", "discord.", "2026"] {
            assert!(!text.contains(secret), "{secret} is in:\n{text}");
        }
    }

    #[test]
    fn a_message_without_a_path_is_kept() {
        let status = json!({
            "state": "not_recording",
            "problem": { "reason": "encoder", "message": "no H.264 encoder" },
        });
        assert_eq!(state(&status), "not_recording (encoder: no H.264 encoder)");
    }

    /// A recorder that answers nothing is worth a report of its own.
    #[test]
    fn without_answers_it_says_so() {
        let text = text("2.0.0", "Windows 11", &Answers::default());
        assert!(text.contains("State: unknown"));
        assert!(text.contains("Monitors:\n- unknown"));
    }
}
