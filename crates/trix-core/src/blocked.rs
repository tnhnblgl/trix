//! The failures a user can do something about.
//!
//! Most errors in this crate are a sentence for a log. These three are more:
//! the daemon decides from them whether trying again makes sense, and the tray
//! and the window explain them in their own words. They travel inside
//! `anyhow::Error` like everything else, so callers go on adding context.

use trix_proto::{Problem, Reason};

#[derive(Debug, thiserror::Error)]
pub enum Blocked {
    #[error("monitor {index} not available: {detail}")]
    Monitor { index: u32, detail: String },
    #[error("no hardware H.264 encoder on the capture adapter")]
    Encoder,
    #[error(
        "another trix capture session (record or replay) is already running — stop it before \
         starting a new one"
    )]
    Busy,
}

/// What to tell clients about a recording that failed with `error`.
pub fn problem(error: &anyhow::Error) -> Problem {
    let reason = match error.downcast_ref::<Blocked>() {
        Some(Blocked::Monitor { .. }) => Reason::Monitor,
        Some(Blocked::Encoder) => Reason::Encoder,
        Some(Blocked::Busy) => Reason::Busy,
        None => Reason::Capture,
    };
    Problem { reason, message: format!("{error:#}") }
}

#[cfg(test)]
mod tests {
    use anyhow::{Context as _, anyhow};

    use super::*;

    #[test]
    fn the_reason_survives_added_context() {
        let error = Err::<(), _>(Blocked::Encoder)
            .context("building the encoder")
            .context("failed to start capture")
            .unwrap_err();
        let problem = problem(&error);
        assert_eq!(problem.reason, Reason::Encoder);
        assert_eq!(
            problem.message,
            "failed to start capture: building the encoder: no hardware H.264 encoder on the \
             capture adapter",
            "the whole chain, because this is what ends up in front of whoever debugs it"
        );
    }

    #[test]
    fn anything_else_is_a_capture_problem() {
        let problem = problem(&anyhow!("the device was removed").context("copying the frame"));
        assert_eq!(problem.reason, Reason::Capture);
        assert_eq!(problem.message, "copying the frame: the device was removed");
    }

    /// Through the real lookup. `duplication.rs` has the same test for its own.
    #[test]
    fn a_missing_monitor_is_named_as_one() {
        let error = crate::capture::source::monitor_info(99).err().expect("no 100 monitors here");
        let problem = problem(&error);
        assert_eq!(problem.reason, Reason::Monitor);
        assert!(problem.message.contains("monitor 99 not available"), "{}", problem.message);
    }
}
