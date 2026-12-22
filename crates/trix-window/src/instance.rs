//! One Trix window.
//!
//! Starting Trix again must not open a second window but bring the first one to
//! the front. The two programs find each other through two named events: the
//! second sets `open`, and the first answers with `heard`. The names begin with
//! `Local\`, so they reach as far as the desktop the user is looking at.
//!
//! The answer is there for the moment in which the first window is just closing.
//! Without it, a Trix that is started again right then would signal a program
//! that is on its way out, leave as well, and nothing would open.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, IsIconic, SW_RESTORE, SW_SHOW, SetForegroundWindow,
    ShowWindowAsync,
};
use windows::core::HSTRING;

const NAME: &str = r"Local\Trix-window";

/// How long the first program gets to answer. It does that from a thread which
/// does nothing else, so one that takes longer is gone.
const ANSWER_MS: u32 = 1_000;

struct Event(HANDLE);

// A handle is a number that the whole process may use.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    /// Opens the event, or creates it if this is the first to ask. Says which.
    fn named(name: &str) -> windows::core::Result<(Self, bool)> {
        unsafe {
            let handle = CreateEventW(None, false, false, &HSTRING::from(name))?;
            let first = GetLastError() != ERROR_ALREADY_EXISTS;
            Ok((Self(handle), first))
        }
    }

    fn set(&self) {
        unsafe {
            let _ = SetEvent(self.0);
        }
    }

    fn wait(&self, milliseconds: u32) -> bool {
        unsafe { WaitForSingleObject(self.0, milliseconds) == WAIT_OBJECT_0 }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The right to open the window, held for as long as it is open.
pub struct Instance {
    events: Option<Arc<(Event, Event)>>,
    window: Arc<AtomicIsize>,
    closed: Arc<AtomicBool>,
}

impl Instance {
    /// `None` if a window is open already. It is on its way to the front then,
    /// and there is nothing left to do here.
    pub fn claim() -> Option<Self> {
        Self::claim_named(NAME, ANSWER_MS)
    }

    fn claim_named(name: &str, answer_ms: u32) -> Option<Self> {
        // Twice: the first try may meet a window that is closing, and by the
        // second it has closed.
        for _ in 0..2 {
            let events = Event::named(&format!("{name}-open")).and_then(|(open, first)| {
                Ok((open, Event::named(&format!("{name}-heard"))?.0, first))
            });
            let Ok((open, heard, first)) = events else {
                // Not allowed to touch the names: a Trix that runs as
                // administrator owns them. A second window is better than none.
                return Some(Self::holding(None));
            };
            if first {
                return Some(Self::holding(Some(Arc::new((open, heard)))));
            }
            // This program was started by a click, so it may bring a window to
            // the front, and the one that is open may not. It can hand that
            // right on.
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            open.set();
            if heard.wait(answer_ms) {
                return None;
            }
        }
        None
    }

    fn holding(events: Option<Arc<(Event, Event)>>) -> Self {
        Self {
            events,
            window: Arc::new(AtomicIsize::new(0)),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// From now on, whoever starts Trix again gets `window` in front.
    pub fn show_on_request(&self, window: HWND) {
        self.window.store(window.0 as isize, Ordering::Release);
        let Some(events) = self.events.clone() else {
            return;
        };
        let (window, closed) = (Arc::clone(&self.window), Arc::clone(&self.closed));
        let listen = move || {
            let (open, heard) = &*events;
            while open.wait(INFINITE) {
                if closed.load(Ordering::Acquire) {
                    return;
                }
                bring_to_front(HWND(window.load(Ordering::Acquire) as *mut _));
                heard.set();
            }
        };
        if let Err(error) = std::thread::Builder::new().name("trix-open-again".into()).spawn(listen)
        {
            tracing::warn!(%error, "starting Trix again will not bring this window to the front");
        }
    }

    /// The window is closed, so from now on a new one has to open.
    pub fn window_closed(&self) {
        self.closed.store(true, Ordering::Release);
    }
}

fn bring_to_front(window: HWND) {
    unsafe {
        // Not only when it is minimised: whoever started the first program may
        // have asked Windows to keep its window hidden.
        let how = if IsIconic(window).as_bool() { SW_RESTORE } else { SW_SHOW };
        let _ = ShowWindowAsync(window, how);
        let _ = SetForegroundWindow(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names of their own, so that a test does not call an open Trix to the
    /// front, or wait for one.
    fn name(test: &str) -> String {
        format!(r"Local\Trix-test-{}-{test}", std::process::id())
    }

    #[test]
    fn the_second_one_leaves_because_the_first_one_heard_it() {
        let name = name("second");
        let first = Instance::claim_named(&name, 5_000).expect("nobody was there");
        first.show_on_request(HWND::default());
        assert!(Instance::claim_named(&name, 5_000).is_none());
        assert!(Instance::claim_named(&name, 5_000).is_none(), "and so does the third");
    }

    /// Closed and started again in the same breath. The first program is still
    /// there, but its window is not.
    #[test]
    fn a_closing_window_does_not_swallow_the_next_one() {
        let name = name("closing");
        let first = Instance::claim_named(&name, 5_000).expect("nobody was there");
        first.show_on_request(HWND::default());
        first.window_closed();
        let events = first.events.clone();
        drop(first);
        // The program ends a moment later, and its handles with it.
        let ends = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(events);
        });
        assert!(Instance::claim_named(&name, 300).is_some());
        ends.join().expect("it ends");
    }

    #[test]
    fn the_name_is_free_again_once_the_program_is_gone() {
        let name = name("free");
        drop(Instance::claim_named(&name, 0).expect("nobody was there"));
        assert!(Instance::claim_named(&name, 0).is_some());
    }
}
