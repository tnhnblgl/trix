//! What the recorder is doing, in the words every client gets.
//!
//! Part of every `status` answer and the whole of the `state_changed` event.
//! The older `armed` flag and the `armed` / `disarmed` events only say
//! "recording or not" and stay for clients that know nothing else.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The states a client has to tell apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecorderState {
    /// Nobody has asked for a recording since the recorder started.
    Idle,
    /// Recording: the clip hotkey saves what just happened.
    Ready,
    /// The user stopped it.
    Paused,
    /// It should be recording and is not. [`StateReport::problem`] says why.
    NotRecording,
}

impl RecorderState {
    /// The name on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Ready => "ready",
            Self::Paused => "paused",
            Self::NotRecording => "not_recording",
        }
    }
}

/// Why nothing is being recorded, as far as the user can do something about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The clips folder is missing or read-only.
    ClipDir,
    /// The chosen monitor is not connected.
    Monitor,
    /// The graphics card that drives the monitor has no H.264 encoder.
    Encoder,
    /// Another recording, such as `trix replay`, holds the only slot.
    Busy,
    /// Anything else that keeps the screen from being captured.
    Capture,
}

impl Reason {
    /// The name on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClipDir => "clip_dir",
            Self::Monitor => "monitor",
            Self::Encoder => "encoder",
            Self::Busy => "busy",
            Self::Capture => "capture",
        }
    }

    /// The same thing in one sentence, for a person. The recorder's tray icon
    /// and the window both say it, so they say it in the same words.
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::ClipDir => "The clips folder can't be used.",
            Self::Monitor => "The chosen monitor isn't connected.",
            Self::Encoder => "This graphics card has no video encoder Trix can use.",
            Self::Busy => "Another Trix recording is running.",
            Self::Capture => "The screen can't be captured right now.",
        }
    }
}

/// What stands in the way of a recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub reason: Reason,
    /// The recorder's own full words, for a log or a details line. What a person
    /// reads first is [`Reason::sentence`].
    pub message: String,
}

/// The recorder's state, why it is not recording although it should, and the
/// game it is recording for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateReport {
    pub state: RecorderState,
    /// Set exactly while `state` is [`RecorderState::NotRecording`].
    pub problem: Option<Problem>,
    /// The name of the game being played, if it is on the list, in every state.
    #[serde(default)]
    pub game: Option<String>,
}

impl StateReport {
    /// A state that needs no explanation.
    pub const fn of(state: RecorderState) -> Self {
        Self { state, problem: None, game: None }
    }

    /// Everything in here as JSON fields.
    ///
    /// By hand, because the daemon adds them to `status` on a path any socket
    /// message reaches, and going through serde there would mean answering for
    /// an error that cannot happen. The test below keeps the two in step.
    pub fn to_fields(&self) -> Map<String, Value> {
        let problem = match &self.problem {
            Some(problem) => {
                let mut fields = Map::new();
                fields.insert("reason".to_string(), Value::from(problem.reason.as_str()));
                fields.insert("message".to_string(), Value::from(problem.message.as_str()));
                Value::Object(fields)
            }
            None => Value::Null,
        };
        let mut fields = Map::new();
        fields.insert("state".to_string(), Value::from(self.state.as_str()));
        fields.insert("problem".to_string(), problem);
        fields.insert("game".to_string(), Value::from(self.game.clone()));
        fields
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: [RecorderState; 4] = [
        RecorderState::Idle,
        RecorderState::Ready,
        RecorderState::Paused,
        RecorderState::NotRecording,
    ];
    const REASONS: [Reason; 5] =
        [Reason::ClipDir, Reason::Monitor, Reason::Encoder, Reason::Busy, Reason::Capture];

    /// A Rust client decodes with serde what the daemon wrote by hand.
    #[test]
    fn the_handwritten_fields_are_what_serde_reads() {
        let quiet = STATES.map(StateReport::of);
        let troubled = REASONS.map(|reason| StateReport {
            state: RecorderState::NotRecording,
            problem: Some(Problem { reason, message: "why".to_string() }),
            game: None,
        });
        let playing = StateReport {
            game: Some("Counter-Strike 2".to_string()),
            ..StateReport::of(RecorderState::Ready)
        };
        for report in quiet.into_iter().chain(troubled).chain([playing]) {
            let json = Value::Object(report.to_fields());
            assert_eq!(json, serde_json::to_value(&report).unwrap());
            assert_eq!(serde_json::from_value::<StateReport>(json).unwrap(), report);
        }
    }

    /// Published names: a client in another language matches on these.
    #[test]
    fn the_names_on_the_wire_are_fixed() {
        let states = STATES.map(RecorderState::as_str);
        assert_eq!(states, ["idle", "ready", "paused", "not_recording"]);
        let reasons = REASONS.map(Reason::as_str);
        assert_eq!(reasons, ["clip_dir", "monitor", "encoder", "busy", "capture"]);
    }
}
