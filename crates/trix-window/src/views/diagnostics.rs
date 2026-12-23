//! Copies what a bug report needs to know about this computer.

use std::sync::Arc;

use gpui::{ClipboardItem, Context, Task, prelude::*};
use serde_json::Map;

use crate::link::Link;
use crate::model::diagnostics::{self, Answers};
use crate::windows_version;

/// Done once the text is in the clipboard.
pub fn copy<T: 'static>(link: Arc<dyn Link>, cx: &mut Context<T>) -> Task<()> {
    let gathered = cx.background_spawn(async move {
        let answer = |command| link.call(command, Map::new()).unwrap_or_default();
        let answers = Answers {
            status: answer("status"),
            config: answer("config.get"),
            monitors: answer("monitors.list"),
            encoders: answer("encoders.list"),
            share: answer("share.get"),
        };
        diagnostics::text(env!("CARGO_PKG_VERSION"), &windows_version::describe(), &answers)
    });
    cx.spawn(async move |_, cx| {
        let text = gathered.await;
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
    })
}
