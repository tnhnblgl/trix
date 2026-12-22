//! Trix patch: demand-driven frames on Windows.
//!
//! Stock gpui wakes every window at every vblank to ask whether it needs a
//! frame, so an idle window still costs a wake-up per refresh (165 a second
//! on a 165 Hz display). gpui's core already reports when a window needs a
//! frame, through `PlatformWindow::frame_waker` and `schedule_frame`, which
//! the macOS backend uses to pause its display link. Here the vsync thread
//! sleeps on this gate until some window asks.
//!
//! The same change is in gpui since 2026-12-18 (zed-industries/gpui#757), but in
//! no release yet. As there, this patch also:
//! - requests one more frame after each present, so a window goes idle only
//!   after a frame that neither presents nor asks for another, as the macOS
//!   display link does (`WindowsWindow::draw`);
//! - validates the window before the frame instead of after it, so an
//!   invalidation for a frame requested during the frame survives
//!   (`draw_window`);
//! - keeps requesting frames while a touchpad gesture or its inertia runs,
//!   because Direct Manipulation advances only when `draw_window` updates it;
//! - gives a window that just came on screen a frame (`begin_vsync_thread`).

use std::{
    sync::{
        Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

static WOKEN: Mutex<bool> = Mutex::new(false);
static WAKE: Condvar = Condvar::new();

/// Marks a window as wanting a frame and wakes the vsync thread, which
/// invalidates the window at the next vsync once it is on screen.
pub(crate) fn request(demand: &AtomicBool) {
    demand.store(true, Ordering::Release);
    wake();
}

/// Ends the vsync thread's idle wait. The flag latches, so a wake that
/// arrives before the wait is not lost.
fn wake() {
    let mut woken = WOKEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *woken = true;
    WAKE.notify_one();
}

/// Sleeps until a window requests a frame or until `timeout` passes,
/// whichever comes first.
pub(crate) fn wait(timeout: Duration) {
    let woken = WOKEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut woken, _) = WAKE
        .wait_timeout_while(woken, timeout, |woken| !*woken)
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *woken = false;
}
