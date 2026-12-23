//! What the window knows and decides, without anything that draws.
//!
//! Nothing in here touches gpui, the pipe or the clock. What happened and when
//! comes in as arguments, and what to do about it goes out as values, so every
//! rule can be tested by calling it.

pub mod controls;
pub mod diagnostics;
pub mod edit;
pub mod first_run;
pub mod games;
pub mod grid;
pub mod hotkey;
pub mod keys;
pub mod level;
pub mod library;
pub mod playback;
pub mod preferences;
pub mod recorder;
pub mod settings;
pub mod sharing;
pub mod shots;
pub mod text;
pub mod time;
pub mod toasts;
pub mod trim;
pub mod updates;
pub mod volume;
