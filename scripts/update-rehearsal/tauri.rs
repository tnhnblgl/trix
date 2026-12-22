//! As much of Tauri as the updater of 1.x asks for. What it would have told its window is
//! printed.

use std::convert::Infallible;
use std::ops::Deref;
use std::path::Path;

pub use tauri_macros::command;

#[derive(Clone)]
pub struct AppHandle;

impl AppHandle {
    pub fn exit(&self, code: i32) {
        println!("exits");
        std::process::exit(code)
    }
}

pub trait Emitter {
    fn emit<S: serde::Serialize>(&self, event: &str, what: S) -> Result<(), Infallible>;
}

impl Emitter for AppHandle {
    fn emit<S: serde::Serialize>(&self, event: &str, what: S) -> Result<(), Infallible> {
        let what = serde_json::to_string(&what).unwrap_or_default();
        // One for every 64 KB of a download is a lot to read.
        if !what.contains("downloading") {
            println!("{event} {what}");
        }
        Ok(())
    }
}

pub trait Manager {
    fn asset_protocol_scope(&self) -> Scope;
}

impl Manager for AppHandle {
    fn asset_protocol_scope(&self) -> Scope {
        Scope
    }
}

pub struct Scope;

impl Scope {
    pub fn allow_directory(&self, _: impl AsRef<Path>, _: bool) -> Result<(), Infallible> {
        Ok(())
    }
}

pub struct State<'a, T>(pub &'a T);

impl<T> Deref for State<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0
    }
}

pub mod async_runtime {
    use std::convert::Infallible;
    use std::future::{Ready, ready};

    /// Right here, so whoever waits for it never has to.
    pub fn spawn_blocking<T>(work: impl FnOnce() -> T) -> Ready<Result<T, Infallible>> {
        ready(Ok(work()))
    }
}
