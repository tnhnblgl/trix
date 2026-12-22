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

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetProcessInformation,
};

/// Full speed for `process`, whether or not anybody can see it.
pub fn full(process: HANDLE) {
    take_from_windows(process, PROCESS_POWER_THROTTLING_EXECUTION_SPEED);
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
        take_from_windows(unsafe { GetCurrentProcess() }, 0);
    }
}

/// Windows no longer decides about `what`, and none of it slows `process` down.
fn take_from_windows(process: HANDLE, what: u32) {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: what,
        StateMask: 0,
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
    state.ControlMask == PROCESS_POWER_THROTTLING_EXECUTION_SPEED && state.StateMask == 0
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
