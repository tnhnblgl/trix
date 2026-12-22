//! `Trix.exe`: the window, and behind `--background` the recorder.
//!
//! The only program that links both halves, and all it does is choose one. They run as two
//! processes, so that a window that crashes takes no recording with it, and one that is
//! closed gives all of its memory back.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// This is its name on the users' computers.
#![allow(non_snake_case)]

mod leftovers;
mod role;
mod start;
mod trouble;

fn main() -> anyhow::Result<()> {
    start::trix(trix_window::run)
}
