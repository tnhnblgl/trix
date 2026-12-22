//! The mouse pointer, which is in the way while a video fills the screen.

use std::marker::PhantomData;

use windows::Win32::UI::WindowsAndMessaging::ShowCursor;

/// As long as this is there, the pointer cannot be seen on Trix's window.
///
/// Windows counts this for every thread by itself, so it has to stay on the one
/// that draws.
pub struct Hidden(PhantomData<*const ()>);

impl Hidden {
    pub fn new() -> Self {
        unsafe { ShowCursor(false) };
        Self(PhantomData)
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe { ShowCursor(true) };
    }
}
