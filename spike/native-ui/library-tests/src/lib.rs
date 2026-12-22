//! The gpui and Slint spikes share one data layer, `library.rs`. Its tests
//! need neither toolkit, so they run here, where a plain `String` stands in
//! for each toolkit's string type: `cargo test` in this folder.

pub type SharedString = String;

#[path = "../../gpui-library/src/library.rs"]
#[allow(dead_code)]
mod library;
