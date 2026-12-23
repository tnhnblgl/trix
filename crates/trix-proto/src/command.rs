//! The typed command set, parsed out of a [`Request`]'s loose argument bag.

use serde_json::Value;

use crate::game::Game;
use crate::message::Request;
use crate::share::{Part, Secret};

/// Page size when `library.list` omits `limit`.
pub const DEFAULT_LIST_LIMIT: usize = 50;
/// Hard ceiling on `library.list`'s page size.
pub const MAX_LIST_LIMIT: usize = 500;

/// Every command the daemon answers.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Status,
    Arm,
    Disarm,
    Clip,
    ConfigGet,
    /// Changes settings. With `restart` a recording that was opened with other
    /// ones is started anew a second later; without it they wait for the next
    /// `arm`, and the answer names them in `requires_rearm` either way.
    ConfigSet {
        values: serde_json::Map<String, Value>,
        restart: bool,
    },
    /// The games with settings of their own.
    GamesList,
    /// Puts a game on the list, in place of the one with the same program if
    /// there is one. If it is being played and this changes what a recording
    /// needs, the recording is started anew a second later.
    GamesSet {
        game: Game,
    },
    GamesRemove {
        exe: String,
    },
    LibraryList {
        offset: usize,
        limit: usize,
    },
    LibraryDelete {
        clip_id: String,
    },
    LibraryRename {
        clip_id: String,
        title: String,
    },
    LibraryFavorite {
        clip_id: String,
        favorite: bool,
    },
    LibraryReveal {
        clip_id: String,
    },
    /// Every keyframe position in a clip, in milliseconds. The trim bar draws
    /// a tick at each one and snaps the in-point to them (spec §6.3). With
    /// them, how many bytes of the file come before each.
    LibraryKeyframes {
        clip_id: String,
    },
    /// Exports `start_ms..end_ms` of a clip as a **new clip in the library**,
    /// answering with its `ClipMeta`.
    ///
    /// No `dest`: the daemon allocates the id and the path, because an export
    /// that landed outside the clip directory would be invisible to every
    /// other `library.*` command. `mode` is on the wire so that `precise`
    /// slots in without a protocol change, but the daemon currently answers
    /// anything other than `fast` with an error.
    LibraryExport {
        clip_id: String,
        start_ms: u64,
        end_ms: u64,
        mode: String,
    },
    /// Writes a screenshot from the live capture session.
    ///
    /// A command rather than hotkey-only wiring, so the tray, the desktop app and
    /// any third-party client reach it the same way — spec §3.2's rule that the
    /// UI holds no privilege the socket does not.
    Screenshot,
    ShotsList {
        offset: usize,
        limit: usize,
    },
    ShotsDelete {
        shot_id: String,
    },
    ShotsReveal {
        shot_id: String,
    },
    /// Puts an already-saved screenshot back on the clipboard.
    ///
    /// The daemon's job rather than the app's: the window is not resident, so a
    /// copy implemented in the app would be unavailable in exactly the situation
    /// the Screenshots tab is open to serve.
    ShotsCopy {
        shot_id: String,
    },
    MonitorsList,
    /// Available capture endpoints; does not open any microphone stream.
    AudioInputs,
    /// Read captured microphone peak and renew the short metering lease.
    AudioInputLevel,
    EncodersList,
    StatsSubscribe {
        enabled: bool,
    },
    /// Opens the "change clips folder" dialog. Answers immediately for the
    /// same reason [`Self::SoundPick`] does, and the result arrives the same
    /// way: as a `config_changed` event carrying the new `clip_dir`.
    ///
    /// The tray has had this dialog all along; this is the settings page
    /// asking for the same one, so both end at the same handler.
    FolderPick,
    /// Opens the "choose a sound" dialog. Answers immediately: the dialog
    /// outlives the request by as long as the user takes to browse, and the
    /// result arrives as a `config_changed` event, not as this reply.
    SoundPick,
    /// Plays the configured clip sound once, so the user can hear what they
    /// just chose without saving a clip.
    SoundTest,
    /// The channel, the server's boost level, and what is on its way.
    ShareGet,
    /// Asks Discord about the address of a webhook, and shares there from then
    /// on. The channel before it stays if Discord does not know the new one.
    ShareConnect {
        address: Secret,
    },
    ShareDisconnect,
    /// The server's boost level, which Discord does not tell.
    ShareSet {
        boost_level: u8,
    },
    /// Sends a clip, or a part of it, and with `shrink` makes it fit first.
    /// Answered at once: how it goes comes as `share_changed`, and once it is
    /// there as `clip_changed`.
    ShareSend {
        clip_id: String,
        shrink: bool,
        part: Option<Part>,
    },
    /// A link to the video that was posted, and until when it works.
    ShareLink {
        clip_id: String,
    },
    /// Stops sending a clip, or forgets that it could not be sent.
    ShareCancel {
        clip_id: String,
    },
    /// Deletes the post of a clip. The clip itself stays.
    ShareDelete {
        clip_id: String,
    },
    /// Ends the daemon process. Answered before the process exits, so the
    /// caller can tell a clean shutdown from a crashed socket.
    Shutdown,
}

impl Command {
    /// `Err` is the text of the error response — it is shown to whoever is
    /// driving the socket, so it names the command and the missing argument.
    pub fn parse(req: &Request) -> Result<Self, String> {
        let cmd = req.cmd.as_str();
        Ok(match cmd {
            "status" => Self::Status,
            "arm" => Self::Arm,
            "disarm" => Self::Disarm,
            "clip" => Self::Clip,
            "config.get" => Self::ConfigGet,
            "config.set" => {
                let (values, restart) = match req.args.get("values") {
                    Some(Value::Object(map)) => match req.args.get("restart") {
                        None => (map.clone(), false),
                        Some(Value::Bool(restart)) => (map.clone(), *restart),
                        Some(_) => {
                            return Err("config.set: \"restart\" must be true or false".into());
                        }
                    },
                    Some(_) => return Err("config.set: \"values\" must be an object".into()),
                    // Bare form: every argument other than id/cmd is a config key.
                    None => (req.args.clone(), false),
                };
                if values.is_empty() {
                    return Err("config.set requires at least one key to set".into());
                }
                Self::ConfigSet { values, restart }
            }
            "games.list" => Self::GamesList,
            "games.set" => {
                let game = req.args.get("game").ok_or("games.set requires \"game\"")?;
                let game = serde_json::from_value(game.clone())
                    .map_err(|e| format!("games.set: \"game\" is no game: {e}"))?;
                Self::GamesSet { game }
            }
            "games.remove" => Self::GamesRemove { exe: str_arg(req, "exe")? },
            "library.list" => Self::LibraryList {
                offset: usize_arg(req, "offset", 0)?,
                limit: usize_arg(req, "limit", DEFAULT_LIST_LIMIT)?.min(MAX_LIST_LIMIT),
            },
            "library.delete" => Self::LibraryDelete { clip_id: str_arg(req, "clip_id")? },
            "library.rename" => Self::LibraryRename {
                clip_id: str_arg(req, "clip_id")?,
                title: str_arg(req, "title")?,
            },
            "library.favorite" => Self::LibraryFavorite {
                clip_id: str_arg(req, "clip_id")?,
                favorite: bool_arg(req, "favorite")?,
            },
            "library.reveal" => Self::LibraryReveal { clip_id: str_arg(req, "clip_id")? },
            "library.keyframes" => Self::LibraryKeyframes { clip_id: str_arg(req, "clip_id")? },
            "library.export" => Self::LibraryExport {
                clip_id: str_arg(req, "clip_id")?,
                start_ms: u64_arg(req, "start_ms")?,
                end_ms: u64_arg(req, "end_ms")?,
                mode: req.args.get("mode").and_then(Value::as_str).unwrap_or("fast").to_string(),
            },
            "screenshot" => Self::Screenshot,
            "shots.list" => Self::ShotsList {
                offset: usize_arg(req, "offset", 0)?,
                limit: usize_arg(req, "limit", DEFAULT_LIST_LIMIT)?.min(MAX_LIST_LIMIT),
            },
            "shots.delete" => Self::ShotsDelete { shot_id: str_arg(req, "shot_id")? },
            "shots.reveal" => Self::ShotsReveal { shot_id: str_arg(req, "shot_id")? },
            "shots.copy" => Self::ShotsCopy { shot_id: str_arg(req, "shot_id")? },
            "monitors.list" => Self::MonitorsList,
            "audio.inputs" => Self::AudioInputs,
            "audio.input_level" => Self::AudioInputLevel,
            "encoders.list" => Self::EncodersList,
            "stats.subscribe" => Self::StatsSubscribe { enabled: bool_arg(req, "enabled")? },
            "folder.pick" => Self::FolderPick,
            "sound.pick" => Self::SoundPick,
            "sound.test" => Self::SoundTest,
            "share.get" => Self::ShareGet,
            "share.connect" => Self::ShareConnect { address: Secret(str_arg(req, "address")?) },
            "share.disconnect" => Self::ShareDisconnect,
            "share.set" => Self::ShareSet {
                boost_level: match u64_arg(req, "boost_level")? {
                    // It raises nothing.
                    0 | 1 => 0,
                    2 => 2,
                    3 => 3,
                    other => return Err(format!("share.set: there is no boost level {other}")),
                },
            },
            "share.send" => Self::ShareSend {
                clip_id: str_arg(req, "clip_id")?,
                shrink: bool_arg(req, "shrink")?,
                part: part(req)?,
            },
            "share.link" => Self::ShareLink { clip_id: str_arg(req, "clip_id")? },
            "share.cancel" => Self::ShareCancel { clip_id: str_arg(req, "clip_id")? },
            "share.delete" => Self::ShareDelete { clip_id: str_arg(req, "clip_id")? },
            "shutdown" => Self::Shutdown,
            other => return Err(format!("unknown command {other:?}")),
        })
    }
}

fn str_arg(req: &Request, key: &str) -> Result<String, String> {
    req.args
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{} requires a string {key:?}", req.cmd))
}

fn bool_arg(req: &Request, key: &str) -> Result<bool, String> {
    req.args
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{} requires a boolean {key:?}", req.cmd))
}

fn u64_arg(req: &Request, key: &str) -> Result<u64, String> {
    req.args
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("{} requires a non-negative integer {key:?}", req.cmd))
}

/// Both ends of it, or neither.
fn part(req: &Request) -> Result<Option<Part>, String> {
    if !["start_ms", "end_ms"].iter().any(|key| req.args.contains_key(*key)) {
        return Ok(None);
    }
    let part = Part { start_ms: u64_arg(req, "start_ms")?, end_ms: u64_arg(req, "end_ms")? };
    if part.start_ms >= part.end_ms {
        return Err(format!("{}: the part ends before it starts", req.cmd));
    }
    Ok(Some(part))
}

/// An absent argument means `default`; a present one that is not a
/// non-negative whole number is an error, matching [`str_arg`] and
/// [`bool_arg`]. Silently defaulting a bad page number would let a UI's paging
/// bug read as an empty library instead of a mistake.
///
/// `try_from` rather than `as`: on a 32-bit target `as` would wrap a huge
/// value into a small one instead of rejecting it.
fn usize_arg(req: &Request, key: &str, default: usize) -> Result<usize, String> {
    match req.args.get(key) {
        None => Ok(default),
        Some(value) => value.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| {
            format!("{} requires {key:?} to be a non-negative whole number", req.cmd)
        }),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, json};

    use super::*;
    use crate::message::decode_request;

    fn parse(line: &str) -> (u64, Result<Command, String>) {
        let req = decode_request(line).expect("line should decode as a request");
        (req.id, Command::parse(&req))
    }

    #[test]
    fn parses_the_spec_example() {
        let (id, cmd) = parse(r#"{"id":7,"cmd":"arm"}"#);
        assert_eq!(id, 7);
        assert_eq!(cmd.unwrap(), Command::Arm);
    }

    /// The whole reason parsing is two-stage: an unknown command must still
    /// leave the id available for the error response.
    #[test]
    fn unknown_command_fails_but_keeps_the_id() {
        let (id, cmd) = parse(r#"{"id":42,"cmd":"launch_missiles"}"#);
        assert_eq!(id, 42);
        assert!(cmd.unwrap_err().contains("launch_missiles"));
    }

    #[test]
    fn library_list_defaults_and_clamps() {
        let (_, cmd) = parse(r#"{"id":1,"cmd":"library.list"}"#);
        assert_eq!(cmd.unwrap(), Command::LibraryList { offset: 0, limit: DEFAULT_LIST_LIMIT });

        let (_, cmd) = parse(r#"{"id":1,"cmd":"library.list","offset":40,"limit":99999}"#);
        assert_eq!(
            cmd.unwrap(),
            Command::LibraryList { offset: 40, limit: MAX_LIST_LIMIT },
            "an unbounded limit would let one request materialize the entire library"
        );
    }

    /// A wrong-type page argument must be refused, not quietly replaced by the
    /// default — otherwise a UI's paging bug looks like an empty library
    /// rather than a mistake it can see and fix.
    #[test]
    fn a_wrong_type_page_argument_is_an_error_not_a_silent_default() {
        for line in [
            r#"{"id":1,"cmd":"library.list","offset":-5}"#,
            r#"{"id":1,"cmd":"library.list","offset":1.5}"#,
            r#"{"id":1,"cmd":"library.list","limit":"ten"}"#,
            r#"{"id":1,"cmd":"library.list","limit":null}"#,
        ] {
            let (_, cmd) = parse(line);
            let err = cmd.expect_err(&format!("{line} should be refused"));
            assert!(err.contains("library.list"), "error should name the command: {err}");
        }

        let (_, cmd) = parse(r#"{"id":1,"cmd":"library.list","offset":-5}"#);
        assert!(
            cmd.unwrap_err().contains("offset"),
            "the error should name which argument was wrong"
        );
    }

    #[test]
    fn a_change_says_whether_the_recording_may_restart_for_it() {
        let set = |line: &str| match parse(line).1 {
            Ok(Command::ConfigSet { values, restart }) => Ok((values.len(), restart)),
            Ok(other) => panic!("{other:?} is no config.set"),
            Err(e) => Err(e),
        };
        let values = r#""values":{"fps":30,"replay_seconds":20}"#;
        assert_eq!(set(&format!(r#"{{"id":1,"cmd":"config.set",{values}}}"#)), Ok((2, false)));
        assert_eq!(
            set(&format!(r#"{{"id":1,"cmd":"config.set",{values},"restart":true}}"#)),
            Ok((2, true))
        );
        // Without `values` every argument is a setting, this one too, and the
        // daemon has none of that name.
        assert_eq!(set(r#"{"id":1,"cmd":"config.set","fps":30,"restart":true}"#), Ok((2, false)));

        let wrong = set(&format!(r#"{{"id":1,"cmd":"config.set",{values},"restart":1}}"#));
        assert!(wrong.expect_err("1 is not a yes").contains("restart"));
    }

    #[test]
    fn the_games_commands_parse_with_their_arguments() {
        assert_eq!(parse(r#"{"id":1,"cmd":"games.list"}"#).1, Ok(Command::GamesList));
        let set =
            r#"{"id":1,"cmd":"games.set","game":{"exe":"a.exe","name":"A","settings":{"fps":30}}}"#;
        let game = Game {
            exe: "a.exe".to_string(),
            name: "A".to_string(),
            path: String::new(),
            settings: Map::from_iter([("fps".to_string(), json!(30))]),
        };
        assert_eq!(parse(set).1, Ok(Command::GamesSet { game }));
        let remove = parse(r#"{"id":1,"cmd":"games.remove","exe":"a.exe"}"#).1;
        assert_eq!(remove, Ok(Command::GamesRemove { exe: "a.exe".to_string() }));
    }

    #[test]
    fn a_games_command_without_its_game_says_what_is_missing() {
        for (line, missing) in [
            (r#"{"id":1,"cmd":"games.set"}"#, "game"),
            (r#"{"id":1,"cmd":"games.set","game":{"exe":"a.exe"}}"#, "name"),
            (r#"{"id":1,"cmd":"games.set","game":"a.exe"}"#, "game"),
            (r#"{"id":1,"cmd":"games.remove"}"#, "exe"),
        ] {
            let error = parse(line).1.expect_err(line);
            assert!(error.contains("games.") && error.contains(missing), "{line}: {error}");
        }
    }

    #[test]
    fn the_sharing_commands_parse_with_their_arguments() {
        let id = || "20261222_211405".to_string();
        let send = |shrink, part| Command::ShareSend { clip_id: id(), shrink, part };
        let part = Some(Part { start_ms: 9400, end_ms: 20900 });
        let clip = json!({"clip_id": id()});
        for (cmd, args, expected) in [
            ("share.get", json!({}), Command::ShareGet),
            (
                "share.connect",
                json!({"address": "https://…"}),
                Command::ShareConnect { address: Secret("https://…".to_string()) },
            ),
            ("share.disconnect", json!({}), Command::ShareDisconnect),
            ("share.set", json!({"boost_level": 3}), Command::ShareSet { boost_level: 3 }),
            // The same as none, so it is kept as none.
            ("share.set", json!({"boost_level": 1}), Command::ShareSet { boost_level: 0 }),
            ("share.send", json!({"clip_id": id(), "shrink": true}), send(true, None)),
            (
                "share.send",
                json!({"clip_id": id(), "shrink": false, "start_ms": 9400, "end_ms": 20900}),
                send(false, part),
            ),
            ("share.link", clip.clone(), Command::ShareLink { clip_id: id() }),
            ("share.cancel", clip.clone(), Command::ShareCancel { clip_id: id() }),
            ("share.delete", clip, Command::ShareDelete { clip_id: id() }),
        ] {
            assert_eq!(Command::parse(&req(cmd, args)), Ok(expected));
        }
    }

    #[test]
    fn a_sharing_command_that_makes_no_sense_is_refused() {
        for (cmd, args, said) in [
            ("share.connect", json!({}), "address"),
            ("share.set", json!({"boost_level": 4}), "4"),
            ("share.set", json!({"boost_level": "2"}), "boost_level"),
            ("share.send", json!({"clip_id": "a"}), "shrink"),
            ("share.send", json!({"clip_id": "a", "shrink": false, "start_ms": 1}), "end_ms"),
            ("share.send", json!({"clip_id": "a", "shrink": false, "end_ms": 1}), "start_ms"),
            (
                "share.send",
                json!({"clip_id": "a", "shrink": false, "start_ms": 2, "end_ms": 2}),
                "part",
            ),
            ("share.link", json!({}), "clip_id"),
        ] {
            let error = Command::parse(&req(cmd, args.clone())).expect_err(cmd);
            assert!(error.contains(cmd) && error.contains(said), "{cmd} {args}: {error}");
        }
    }

    /// The address is in this one, and commands are the kind of thing that gets
    /// logged one day.
    #[test]
    fn the_address_of_a_channel_does_not_show_in_the_command() {
        let args = json!({"address": "https://discord.com/api/webhooks/123/token"});
        let command = Command::parse(&req("share.connect", args)).unwrap();
        assert_eq!(format!("{command:?}"), "ShareConnect { address: Secret }");
    }

    #[test]
    fn missing_arguments_are_named_in_the_error() {
        let (_, cmd) = parse(r#"{"id":1,"cmd":"library.rename","id_":"x"}"#);
        let err = cmd.unwrap_err();
        assert!(err.contains("library.rename"), "error should name the command: {err}");
        assert!(err.contains("clip_id"), "error should name the missing argument: {err}");
    }

    #[test]
    fn the_dialog_commands_parse() {
        assert_eq!(parse(r#"{"id":0,"cmd":"folder.pick"}"#).1, Ok(Command::FolderPick));
        assert_eq!(parse(r#"{"id":1,"cmd":"sound.pick"}"#).1, Ok(Command::SoundPick));
        assert_eq!(parse(r#"{"id":2,"cmd":"sound.test"}"#).1, Ok(Command::SoundTest));
    }

    #[test]
    fn microphone_commands_parse_without_arguments() {
        assert_eq!(parse(r#"{"id":1,"cmd":"audio.inputs"}"#).1, Ok(Command::AudioInputs));
        assert_eq!(parse(r#"{"id":2,"cmd":"audio.input_level"}"#).1, Ok(Command::AudioInputLevel));
    }

    #[test]
    fn stats_subscribe_carries_its_flag() {
        let (_, cmd) = parse(r#"{"id":1,"cmd":"stats.subscribe","enabled":true}"#);
        assert_eq!(cmd.unwrap(), Command::StatsSubscribe { enabled: true });
    }

    /// A request with no id cannot be answered in the normal shape at all.
    #[test]
    fn a_line_without_an_id_is_not_a_request() {
        assert!(decode_request(r#"{"cmd":"arm"}"#).is_err());
        assert!(decode_request("not json at all").is_err());
    }

    /// The app sends this before replacing trix-daemon.exe on disk. It is the
    /// only command whose success the caller confirms by watching the process
    /// leave, so it must parse from a bare request with no arguments.
    #[test]
    fn shutdown_parses_with_no_arguments() {
        let (id, cmd) = parse(r#"{"id":3,"cmd":"shutdown"}"#);
        assert_eq!(id, 3);
        assert_eq!(cmd.unwrap(), Command::Shutdown);
    }

    #[test]
    fn library_keyframes_needs_a_clip_id() {
        let req = Request {
            id: 1,
            cmd: "library.keyframes".into(),
            args: serde_json::from_str(r#"{"clip_id":"20260822_101500"}"#).unwrap(),
        };
        assert_eq!(
            Command::parse(&req),
            Ok(Command::LibraryKeyframes { clip_id: "20260822_101500".into() })
        );

        let bare = Request { id: 1, cmd: "library.keyframes".into(), args: Map::new() };
        assert!(Command::parse(&bare).is_err(), "a missing clip_id must be an error response");
    }

    #[test]
    fn library_export_defaults_mode_to_fast() {
        let req = Request {
            id: 2,
            cmd: "library.export".into(),
            args: serde_json::from_str(
                r#"{"clip_id":"20260822_101500","start_ms":1000,"end_ms":4000}"#,
            )
            .unwrap(),
        };
        assert_eq!(
            Command::parse(&req),
            Ok(Command::LibraryExport {
                clip_id: "20260822_101500".into(),
                start_ms: 1000,
                end_ms: 4000,
                mode: "fast".into(),
            }),
            "an omitted mode is fast -- the only mode that exists"
        );
    }

    #[test]
    fn library_export_requires_both_bounds() {
        let req = Request {
            id: 3,
            cmd: "library.export".into(),
            args: serde_json::from_str(r#"{"clip_id":"20260822_101500","start_ms":1000}"#).unwrap(),
        };
        let error = Command::parse(&req).expect_err("a missing end_ms must be refused");
        assert!(error.contains("end_ms"), "the message must name the missing argument: {error}");
    }

    fn req(cmd: &str, args: serde_json::Value) -> Request {
        Request { id: 1, cmd: cmd.to_string(), args: args.as_object().cloned().unwrap_or_default() }
    }

    #[test]
    fn the_shots_commands_parse_with_their_arguments() {
        assert_eq!(Command::parse(&req("screenshot", json!({}))).unwrap(), Command::Screenshot);
        assert_eq!(
            Command::parse(&req("shots.list", json!({}))).unwrap(),
            Command::ShotsList { offset: 0, limit: DEFAULT_LIST_LIMIT },
            "shots.list must default exactly as library.list does"
        );
        assert_eq!(
            Command::parse(&req("shots.list", json!({"offset": 5, "limit": 9000}))).unwrap(),
            Command::ShotsList { offset: 5, limit: MAX_LIST_LIMIT },
            "the page ceiling is shared with library.list, not reinvented"
        );
        for (cmd, expected) in [
            ("shots.delete", Command::ShotsDelete { shot_id: "20260827_143012".into() }),
            ("shots.reveal", Command::ShotsReveal { shot_id: "20260827_143012".into() }),
            ("shots.copy", Command::ShotsCopy { shot_id: "20260827_143012".into() }),
        ] {
            assert_eq!(
                Command::parse(&req(cmd, json!({"shot_id": "20260827_143012"}))).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn a_shots_command_without_its_id_is_refused_by_name() {
        for cmd in ["shots.delete", "shots.reveal", "shots.copy"] {
            let err = Command::parse(&req(cmd, json!({}))).expect_err("must not parse");
            // The message reaches whoever is driving the socket, so it names both
            // the command and the argument it wanted.
            assert!(err.contains(cmd), "{err:?} should name the command");
            assert!(err.contains("shot_id"), "{err:?} should name the argument");
        }
    }
}
