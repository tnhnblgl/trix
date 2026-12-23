//! How fast Windows lets a program run.
//!
//! Windows 11 keeps a program that nobody can see on the small cores of the
//! processor and lets those run slowly. What such a program starts begins the
//! same way. For the recorder that is right, because the big cores are for the
//! game. But a click on its icon has it start the window, and that took a
//! second to open instead of a fifth of one.
//!
//! It does not happen to what a script or a terminal starts. Only a Trix that
//! was opened like any other program shows it, once its window is closed.
//!
//! What sends a clip is told to stay on the small cores, however it was started.
//! Making a clip smaller takes a third longer there at most, and the big cores
//! are free for the game.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetProcessInformation,
};

/// Full speed for `process`, whether or not anybody can see it.
pub fn full(process: HANDLE) {
    tell_windows(process, PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0);
}

/// The small cores for `process`, for as long as it runs.
pub(crate) fn behind(process: HANDLE) {
    let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    tell_windows(process, speed, speed);
}

/// Full speed for this program until this is dropped. Then it is up to Windows
/// again.
#[must_use]
pub struct FullSpeed(());

impl FullSpeed {
    pub fn begin() -> Self {
        full(unsafe { GetCurrentProcess() });
        Self(())
    }
}

impl Drop for FullSpeed {
    fn drop(&mut self) {
        tell_windows(unsafe { GetCurrentProcess() }, 0, 0);
    }
}

/// Windows no longer decides about `what`. As much of it as is in `slowed` slows
/// `process` down.
fn tell_windows(process: HANDLE, what: u32, slowed: u32) {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: what,
        StateMask: slowed,
    };
    let set = unsafe {
        SetProcessInformation(
            process,
            ProcessPowerThrottling,
            std::ptr::from_ref(&state).cast(),
            size_of_val(&state) as u32,
        )
    };
    if let Err(error) = set {
        tracing::debug!(%error, "how fast this runs stays up to Windows");
    }
}

#[cfg(test)]
pub(crate) fn is_full(process: HANDLE) -> bool {
    said_to(process) == (PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0)
}

#[cfg(test)]
pub(crate) fn is_behind(process: HANDLE) -> bool {
    let slowed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    said_to(process) == (slowed, slowed)
}

/// What Windows no longer decides about this process, and what slows it down.
#[cfg(test)]
fn said_to(process: HANDLE) -> (u32, u32) {
    use windows::Win32::System::Threading::GetProcessInformation;
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    unsafe {
        GetProcessInformation(
            process,
            ProcessPowerThrottling,
            std::ptr::from_mut(&mut state).cast(),
            size_of_val(&state) as u32,
        )
        .expect("Windows says how fast a process may run");
    }
    (state.ControlMask, state.StateMask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_speed_is_given_back() {
        let own = unsafe { GetCurrentProcess() };
        assert!(!is_full(own));
        let speed = FullSpeed::begin();
        assert!(is_full(own));
        drop(speed);
        assert!(!is_full(own));
    }
}
