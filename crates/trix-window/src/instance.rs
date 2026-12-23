//! One Trix window.
//!
//! Starting Trix again must not open a second window but bring the first one to
//! the front. The program that opens the window holds a named mutex. A second one
//! finds it taken, sets the event `open`, and leaves when the first has answered
//! with `heard`. The names begin with `Local\`, so they reach as far as the
//! desktop the user is looking at.
//!
//! The answer is there for the moment in which the first window is just closing.
//! Without it, a Trix that is started again right then would signal a program
//! that is on its way out, leave as well, and nothing would open. Instead it gets
//! the mutex, and opens the next window.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, WAIT_ABANDONED_0, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, INFINITE, ReleaseMutex, SetEvent, WaitForMultipleObjects,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, IsIconic, SW_RESTORE, SW_SHOW, SetForegroundWindow,
    ShowWindowAsync,
};
use windows::core::HSTRING;

const NAME: &str = r"Local\Trix-window";

/// How long the first program gets to answer. One that takes longer is still
/// starting, and hears it once its window is there.
const ANSWER_MS: u32 = 1_000;

/// Something in Windows that every Trix finds by its name.
struct Named(HANDLE);

// A handle is a number that the whole process may use.
unsafe impl Send for Named {}
unsafe impl Sync for Named {}

impl Drop for Named {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct Signals {
    /// The mutex. It belongs to a thread, and Windows takes it back from a
    /// program that ends without giving it back.
    right: Named,
    open: Named,
    heard: Named,
}

impl Signals {
    fn named(name: &str) -> windows::core::Result<Self> {
        let event = |what: &str| {
            let name = HSTRING::from(format!("{name}-{what}"));
            unsafe { CreateEventW(None, false, false, &name) }.map(Named)
        };
        let right = unsafe { CreateMutexW(None, false, &HSTRING::from(name)) }.map(Named)?;
        Ok(Self { right, open: event("open")?, heard: event("heard")? })
    }

    /// Waits for the right to open the window, but no longer than until the
    /// program that has it answers.
    fn gets_the_right(&self, milliseconds: u32) -> bool {
        let either = [self.right.0, self.heard.0];
        let came = unsafe { WaitForMultipleObjects(&either, false, milliseconds) };
        came == WAIT_OBJECT_0 || came == WAIT_ABANDONED_0
    }
}

/// The right to open the window, held for as long as it is open.
pub struct Instance {
    signals: Option<Arc<Signals>>,
    window: Arc<AtomicIsize>,
    closed: Arc<AtomicBool>,
}

impl Instance {
    /// `None` if a window is open already. It is on its way to the front then,
    /// and there is nothing left to do here.
    ///
    /// The right belongs to the thread that calls this.
    pub fn claim() -> Option<Self> {
        Self::claim_named(NAME, ANSWER_MS)
    }

    fn claim_named(name: &str, answer_ms: u32) -> Option<Self> {
        let Ok(signals) = Signals::named(name) else {
            // Not allowed to touch the names: a Trix that runs as administrator
            // owns them. A second window is better than none.
            return Some(Self::holding(None));
        };
        if !signals.gets_the_right(0) {
            // This program was started by a click, so it may bring a window to
            // the front, and the one that is open may not until it is told.
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = SetEvent(signals.open.0);
            }
            if !signals.gets_the_right(answer_ms) {
                return None;
            }
        }
        Some(Self::holding(Some(Arc::new(signals))))
    }

    fn holding(signals: Option<Arc<Signals>>) -> Self {
        Self {
            signals,
            window: Arc::new(AtomicIsize::new(0)),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// From now on, whoever starts Trix again gets `window` in front.
    pub fn show_on_request(&self, window: HWND) {
        self.window.store(window.0 as isize, Ordering::Release);
        let Some(signals) = self.signals.clone() else {
            return;
        };
        let (window, closed) = (Arc::clone(&self.window), Arc::clone(&self.closed));
        let listen = move || {
            while unsafe { WaitForSingleObject(signals.open.0, INFINITE) } == WAIT_OBJECT_0 {
                if closed.load(Ordering::Acquire) {
                    return;
                }
                bring_to_front(HWND(window.load(Ordering::Acquire) as *mut _));
                unsafe {
                    let _ = SetEvent(signals.heard.0);
                }
            }
        };
        if let Err(error) = std::thread::Builder::new().name("trix-open-again".into()).spawn(listen)
        {
            tracing::warn!(%error, "starting Trix again will not bring this window to the front");
        }
    }

    /// The window is closed, so from now on a new one has to open. To be called
    /// on the thread that has the right.
    pub fn window_closed(&self) {
        self.closed.store(true, Ordering::Release);
        if let Some(signals) = &self.signals {
            unsafe {
                let _ = ReleaseMutex(signals.right.0);
            }
        }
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
    use std::sync::Barrier;
    use std::time::{Duration, Instant};

    use super::*;

    /// Names of their own, so that a test does not call an open Trix to the
    /// front, or wait for one.
    fn name(test: &str) -> String {
        format!(r"Local\Trix-test-{}-{test}", std::process::id())
    }

    /// Starts Trix once more and says whether that opens a window. On a thread
    /// of its own, because the right belongs to the thread that has it.
    fn opens_another(name: &str, answer_ms: u32) -> bool {
        let name = name.to_string();
        std::thread::spawn(move || Instance::claim_named(&name, answer_ms).is_some())
            .join()
            .expect("it starts")
    }

    #[test]
    fn the_second_one_leaves_because_the_first_one_heard_it() {
        let name = name("second");
        let first = Instance::claim_named(&name, 5_000).expect("nobody was there");
        first.show_on_request(HWND::default());
        let started = Instant::now();
        assert!(!opens_another(&name, 5_000));
        assert!(!opens_another(&name, 5_000), "and so does the third");
        assert!(started.elapsed() < Duration::from_secs(4), "it was told, it did not give up");
    }

    /// A double click on the icon: the second program asks before the first one
    /// has a window.
    #[test]
    fn a_double_click_opens_one_window() {
        let name = name("double");
        let first = Instance::claim_named(&name, 5_000).expect("nobody was there");
        let again = name.clone();
        let second = std::thread::spawn(move || Instance::claim_named(&again, 5_000).is_some());
        std::thread::sleep(Duration::from_millis(100));
        assert!(!second.is_finished(), "it waits for an answer");
        first.show_on_request(HWND::default());
        let started = Instant::now();
        assert!(!second.join().expect("it starts"));
        assert!(started.elapsed() < Duration::from_secs(4), "it was told, it did not give up");
    }

    /// Closed and started again in the same breath. The first program is still
    /// there, but its window is not.
    #[test]
    fn a_closing_window_does_not_hold_up_the_next_one() {
        let name = name("closing");
        let first = Instance::claim_named(&name, 5_000).expect("nobody was there");
        first.show_on_request(HWND::default());
        first.window_closed();
        let started = Instant::now();
        assert!(opens_another(&name, 5_000));
        assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
    }

    /// A double click on the icon, just as the window closes.
    #[test]
    fn of_two_that_start_while_it_closes_one_opens() {
        let name = name("two");
        let first = Instance::claim_named(&name, 5_000).expect("nobody was there");
        let both_know = Arc::new(Barrier::new(2));
        let starts = [(); 2].map(|()| {
            let (name, both_know) = (name.clone(), Arc::clone(&both_know));
            std::thread::spawn(move || {
                let claimed = Instance::claim_named(&name, 500);
                // An open window stays open.
                both_know.wait();
                claimed.is_some()
            })
        });
        std::thread::sleep(Duration::from_millis(100));
        first.window_closed();
        drop(first);
        let opened = starts.map(|start| start.join().expect("it starts"));
        assert_eq!(opened.iter().filter(|opened| **opened).count(), 1, "{opened:?}");
    }

    #[test]
    fn a_window_that_crashed_does_not_hold_up_the_next_one() {
        let name = name("crashed");
        let crashes = name.clone();
        std::thread::spawn(move || {
            std::mem::forget(Instance::claim_named(&crashes, 0).expect("nobody was there"));
        })
        .join()
        .expect("it starts");
        assert!(opens_another(&name, 2_000));
    }

    #[test]
    fn the_name_is_free_again_once_the_program_is_gone() {
        let name = name("free");
        drop(Instance::claim_named(&name, 0).expect("nobody was there"));
        assert!(opens_another(&name, 0));
    }
}
