//! The window a video is shown in. It belongs to Trix's own window, and the
//! mouse passes through it: what lies under it is what gets clicked.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, CreateRectRgn, CreateRoundRectRgn, GetStockObject, HBRUSH, HRGN, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, PostMessageW, RegisterClassW,
    SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow, WM_APP,
    WM_NCHITTEST, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_NOPARENTNOTIFY,
};
use windows::core::w;

/// Sent by the player once nothing draws into the window any more.
const LEAVE: u32 = WM_APP + 1;

/// In pixels of the screen, from the corner of Trix's window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub radius: i32,
    /// How many rows at the lower end are not there, so that Trix's own window
    /// shows.
    pub covered: i32,
}

impl Place {
    fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    fn shape(&self) -> (i32, i32, i32, i32) {
        (self.width, self.height, self.radius, self.covered)
    }

    /// `None` if nothing is missing from the rectangle.
    fn region(&self) -> Option<HRGN> {
        let Self { width, height, radius, covered, .. } = *self;
        unsafe {
            if covered > 0 {
                Some(CreateRectRgn(0, 0, width, (height - covered).max(0)))
            } else if radius > 0 {
                Some(CreateRoundRectRgn(0, 0, width + 1, height + 1, 2 * radius, 2 * radius))
            } else {
                None
            }
        }
    }
}

/// Hidden until [`Surface::show`].
pub struct Surface {
    window: HWND,
    place: Cell<Option<Place>>,
}

/// The same window for another thread, which may draw into it and say that it
/// is done. Everything else is done by the thread that made it.
#[derive(Debug, Clone, Copy)]
pub struct Canvas(isize);

impl Surface {
    /// On the thread `parent` belongs to.
    pub fn new(parent: HWND) -> windows::core::Result<Self> {
        let window = unsafe {
            let program = GetModuleHandleW(None)?;
            let class = w!("TrixVideo");
            // Fails from the second time on, because it is there already.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(answer),
                hInstance: program.into(),
                lpszClassName: class,
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_NOPARENTNOTIFY,
                class,
                None,
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                16,
                16,
                Some(parent),
                None,
                Some(program.into()),
                None,
            )?
        };
        Ok(Self { window, place: Cell::new(None) })
    }

    pub fn canvas(&self) -> Canvas {
        Canvas(self.window.0 as isize)
    }

    /// Whether it has another size by that.
    pub fn go(&self, to: Place) -> bool {
        let before = self.place.replace(Some(to));
        if before == Some(to) {
            return false;
        }
        unsafe {
            let how = SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(self.window, None, to.left, to.top, to.width, to.height, how);
        }
        if before.is_none_or(|before| before.shape() != to.shape()) {
            // The window owns the region from then on.
            unsafe { SetWindowRgn(self.window, to.region(), true) };
        }
        before.is_none_or(|before| before.size() != to.size())
    }

    pub fn show(&self) {
        unsafe {
            let _ = ShowWindow(self.window, SW_SHOWNA);
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.window, SW_HIDE);
        }
    }
}

impl Canvas {
    pub fn window(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    /// Takes the window away. Trix's own window may have gone before, and this
    /// one with it.
    pub fn leave(self) {
        unsafe {
            let _ = PostMessageW(Some(self.window()), LEAVE, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn answer(
    window: HWND,
    message: u32,
    wide: WPARAM,
    long: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        LEAVE => {
            unsafe {
                let _ = DestroyWindow(window);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wide, long) },
    }
}
