//! What is on the screen.
//!
//! The views draw what the model says and hand it what the user does. They
//! decide nothing about the recorder themselves.

mod choices;
mod clips;
mod confirm;
mod controls;
mod diagnostics;
mod discord;
mod face;
mod first_run;
mod fitted;
mod gallery;
mod hotkey_field;
mod icons;
mod in_sight;
mod menu;
mod pager;
#[cfg(test)]
mod pictures;
mod prefs;
mod problem_bar;
mod scrollbar;
mod settings;
mod shell;
mod shots;
mod slider;
mod stage;
mod stopped;
#[cfg(test)]
mod tests;
mod text_field;
mod theme;
mod thumbs;
mod title_bar;
mod toasts;
mod updating;
#[cfg(test)]
mod with_recorder;

pub use icons::Icons;
pub use shell::{Shell, bind_keys};
