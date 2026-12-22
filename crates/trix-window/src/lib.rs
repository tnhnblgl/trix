//! The Trix window.
//!
//! `model` knows and decides, `views` draws, and what is left in between talks
//! to Windows. The recorder is another program, reached through `trix-client`
//! like by any other client: this crate must never link it.

mod clock;
mod dialogs;
mod instance;
mod keyboard;
mod link;
mod memory;
pub mod model;
mod opening;
mod pointer;
mod programs;
#[cfg(test)]
mod stand_in;
mod updater;
mod video;
mod views;
mod windows_version;
mod world;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::mpsc;
use gpui::{App, TitlebarOptions, Window, WindowOptions, prelude::*, px, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use trix_client::daemon::{RecorderProgram, Supervisor};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{SW_MAXIMIZE, SW_RESTORE, ShowWindowAsync};

use instance::Instance;
use memory::Memory;
use updater::GitHub;
use views::{Icons, Shell, bind_keys};
use world::World;

/// Opens the window and returns when it is closed, or at once if one is open
/// already, which then comes to the front.
///
/// `recorder` is what to start when no recorder is running. `opened` is called once
/// somebody can see the window, on a thread of its own. If it could not be opened, that
/// never happens, and the answer says why.
pub fn run(
    recorder: RecorderProgram,
    opened: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    let Some(instance) = Instance::claim() else {
        return Ok(());
    };
    let trouble = Rc::new(RefCell::new(None));
    let to_tell = Rc::clone(&trouble);
    gpui_platform::application().with_assets(Icons).run(move |cx: &mut App| {
        // Whoever pinned Trix to the taskbar keeps the pin, whatever the program
        // is called and wherever it lives.
        cx.set_app_identity("dev.trix.desktop", "Trix");
        bind_keys(cx);

        let options = WindowOptions {
            show: false, // `opening` does, and says where.
            window_min_size: Some(size(px(880.0), px(560.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("Trix".into()),
                // Drawn by us.
                appears_transparent: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let opening = cx.open_window(options, |window, cx| {
            let (tell, told) = mpsc::unbounded();
            let supervisor = Supervisor::start_with(recorder, move |notice| {
                // Nobody listens any more once the window has closed.
                let _ = tell.unbounded_send(notice);
            });
            let world = World {
                updater: Arc::new(GitHub(Arc::clone(&supervisor))),
                link: supervisor,
                clock: clock::of_windows(),
                videos: video::of_windows(),
                memory: Memory::of_windows(),
                dialogs: dialogs::of_windows(),
                keyboard: keyboard::of_windows(),
                programs: Arc::new(programs::OfWindows),
            };
            cx.new(|cx| Shell::new(world, told, window, cx))
        });
        cx.spawn(async move |cx| {
            let window = match opening.await {
                Ok(opened) => match opened.update(cx, |_, window, _| handle_of(window)) {
                    Ok(Some(window)) => Ok(window),
                    _ => Err("it closed right away".to_string()),
                },
                Err(error) => Err(format!("{error:#}")),
            };
            let window = match window {
                Ok(window) => window,
                Err(why) => {
                    tracing::error!(%why, "the window did not open");
                    *to_tell.borrow_mut() = Some(why);
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            opening::show(window);
            instance.show_on_request(window);
            cx.update(|cx| cx.on_window_closed(move |_, _| instance.window_closed()).detach());
            if let Err(error) = std::thread::Builder::new().name("trix-opened".into()).spawn(opened)
            {
                tracing::warn!(%error, "nobody is told that the window is open");
            }
        })
        .detach();
    });
    trouble.take().map_or(Ok(()), Err)
}

/// What a click on the middle one of the three window buttons does. gpui can
/// only maximise.
fn toggle_maximized(window: &Window) {
    let how = if window.is_maximized() { SW_RESTORE } else { SW_MAXIMIZE };
    if let Some(window) = handle_of(window) {
        unsafe {
            let _ = ShowWindowAsync(window, how);
        }
    }
}

fn handle_of(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}
