//! What the window needs from the recorder's end.
//!
//! In the program that is [`Supervisor`]. It is behind a trait so that the tests
//! can put a recorder there that exists in memory only.

use serde_json::{Map, Value};
use trix_client::daemon::{Supervisor, pipe_exists};

/// All of it waits for the recorder, so nothing of it is for the thread that
/// draws.
pub trait Link: Send + Sync + 'static {
    fn call(&self, command: &str, args: Map<String, Value>) -> Result<Value, String>;

    fn is_connected(&self) -> bool;

    /// Whether a recorder is running, connected or not.
    fn is_there(&self) -> bool;

    /// Makes sure that a recorder is running. The connection follows on its own.
    fn ensure(&self) -> Result<(), String>;

    /// Asks the recorder to exit, and returns once it has.
    fn stop(&self) -> Result<(), String>;

    /// What the recorder answered, or `None` if it went away instead.
    fn ask(&self, command: &str, args: Map<String, Value>) -> Option<Result<Value, String>> {
        let answer = self.call(command, args);
        if answer.is_err() && !self.is_connected() { None } else { Some(answer) }
    }
}

impl Link for Supervisor {
    fn call(&self, command: &str, args: Map<String, Value>) -> Result<Value, String> {
        self.call(command, args)
    }

    fn is_connected(&self) -> bool {
        self.is_connected()
    }

    fn is_there(&self) -> bool {
        pipe_exists()
    }

    fn ensure(&self) -> Result<(), String> {
        self.ensure()
    }

    fn stop(&self) -> Result<(), String> {
        self.stop()
    }
}
