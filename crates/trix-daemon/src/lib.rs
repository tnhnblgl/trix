//! The recorder: its state, the dispatcher that drives it, the pipe transport,
//! the client registry, the tray icon and the hotkeys, and [`run`], which puts
//! them together.
//!
//! A library, with `trix-daemon.exe` as a thin program around it, for three
//! reasons. `tests/` can drive the transport directly. Code in a bin-only crate
//! that `main` does not reach yet is dead code to the compiler, however well
//! tested it is. And from 2.0 on the same recorder runs inside `Trix.exe`.

pub mod autostart;
pub mod clients;
pub mod com;
pub mod dispatch;
pub mod folder;
mod foreground;
mod games;
mod helper;
pub mod hook;
pub mod pipe;
pub mod presence;
pub mod programs;
pub(crate) mod recorder;
pub mod reveal;
pub mod run;
mod share;
pub mod sound;
pub mod speed;
pub mod state;
pub mod stats;
pub mod tray;
mod tray_icon;
pub mod watch;
pub mod window;
