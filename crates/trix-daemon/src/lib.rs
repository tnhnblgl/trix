//! The recorder: its state, the dispatcher that drives it, the pipe transport,
//! the client registry, the tray icon and the hotkeys, and [`run`], which puts
//! them together. `Trix.exe --background` is all of it.

pub mod autostart;
pub mod clients;
pub mod com;
pub mod dispatch;
pub mod folder;
mod foreground;
mod games;
mod helper;
pub mod hook;
mod known;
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
mod steam;
pub mod tray;
mod tray_icon;
pub mod watch;
pub mod window;
