//! Both ends of the control pipe, read and written so that neither holds up the
//! other.
//!
//! A pipe that is opened the plain way allows one operation at a time. Windows
//! lines up everything that is done to the same file object, and a handle from
//! `try_clone` is a second handle to the same one. A thread that waits for the
//! other end to say something then holds up every thread that has something to
//! say: a window could never send its first request, and the recorder could tell
//! a quiet window nothing. `tests/both_ends.rs` shows it.
//!
//! So the pipe is opened with `FILE_FLAG_OVERLAPPED`. Operations run side by
//! side then, and each half waits for its own. Both ends used to ask the pipe
//! every 25 ms whether something had arrived instead. That worked, and it was
//! most of what an open window cost while nothing happened.
//!
//! What goes over the pipe is none of this crate's business; that is
//! `trix-proto`.

use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle, FromRawHandle as _, OwnedHandle, RawHandle};

use windows::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_CONNECTED,
    ERROR_PIPE_NOT_CONNECTED, HANDLE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, WriteFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::ConnectNamedPipe;
use windows::Win32::System::Threading::CreateEventW;
use windows::core::PCWSTR;

/// Opens the pipe called `path`, for the end that did not create it.
pub fn open(path: &str) -> io::Result<(ReadHalf, WriteHalf)> {
    let pipe = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_OVERLAPPED.0)
        .open(path)?;
    split(pipe.into())
}

/// Waits until somebody opens `pipe`.
///
/// `pipe` has to be created with `FILE_FLAG_OVERLAPPED`, here and in [`split`].
pub fn accept(pipe: &OwnedHandle) -> io::Result<()> {
    let accepted = Half::new(pipe.try_clone()?)?
        // SAFETY: `run` hands over an operation that outlives the call.
        .run(|pipe, operation| unsafe { ConnectNamedPipe(pipe, Some(operation)) });
    match accepted {
        // They were faster than this call.
        Err(e) if is(&e, ERROR_PIPE_CONNECTED) => Ok(()),
        accepted => accepted.map(drop),
    }
}

/// Makes one half for the thread that reads and one for those that write.
pub fn split(pipe: OwnedHandle) -> io::Result<(ReadHalf, WriteHalf)> {
    let read = ReadHalf(Half::new(pipe.try_clone()?)?);
    Ok((read, WriteHalf(Half::new(pipe)?)))
}

/// What the other end says. Waits until it says something, and ends when it is
/// gone.
pub struct ReadHalf(Half);

impl Read for ReadHalf {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        // Windows would wait for something to arrive before it filled nothing.
        if out.is_empty() {
            return Ok(0);
        }
        self.0
            // SAFETY: `out` is borrowed until `run` returns, and Windows is done
            // with it by then.
            .run(|pipe, operation| unsafe { ReadFile(pipe, Some(out), None, Some(operation)) })
            .or_else(end_of_stream_or_error)
    }
}

/// What this end says.
pub struct WriteHalf(Half);

impl WriteHalf {
    /// Makes the read that the other half is waiting in fail. A read that starts
    /// after this is not affected.
    pub fn interrupt_read(&mut self) {
        // It also fails when there is nothing to interrupt.
        // SAFETY: the handle is ours. `&mut self` means that nobody is writing,
        // so a read is all there can be to interrupt.
        let _ = unsafe { CancelIoEx(self.0.pipe(), None) };
    }
}

impl Write for WriteHalf {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        // SAFETY: as in `read`.
        self.0.run(|pipe, operation| unsafe { WriteFile(pipe, Some(data), None, Some(operation)) })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl AsRawHandle for WriteHalf {
    fn as_raw_handle(&self) -> RawHandle {
        self.0.pipe.as_raw_handle()
    }
}

/// Either half. It runs one operation at a time, which `&mut self` in `read` and
/// `write` sees to.
///
/// An `OwnedHandle` and not a `File`, whose `read` and `write` must not be used
/// on a pipe opened this way: they wait for whatever ends first on it, and end
/// the process if that was not their own operation.
struct Half {
    pipe: OwnedHandle,
    /// Signalled when this half's operation is over.
    over: OwnedHandle,
}

impl Half {
    fn new(pipe: OwnedHandle) -> io::Result<Self> {
        // Manual reset, as `GetOverlappedResult` wants it. Starting an operation
        // resets it.
        // SAFETY: the handle is new, so nobody else owns it.
        let over = unsafe {
            let event = CreateEventW(None, true, false, PCWSTR::null()).map_err(as_io_error)?;
            OwnedHandle::from_raw_handle(event.0.cast())
        };
        Ok(Self { pipe, over })
    }

    fn pipe(&self) -> HANDLE {
        HANDLE(self.pipe.as_raw_handle().cast())
    }

    /// Starts an operation and waits until it is over. Returns how many bytes it
    /// moved.
    fn run(
        &self,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> io::Result<usize> {
        let mut operation =
            OVERLAPPED { hEvent: HANDLE(self.over.as_raw_handle().cast()), ..Default::default() };
        let operation = &raw mut operation;
        let mut moved = 0;

        if let Err(e) = start(self.pipe(), operation)
            && e.code() != ERROR_IO_PENDING.to_hresult()
        {
            return Err(as_io_error(e));
        }
        // SAFETY: `operation` is alive until the end of this function. The wait
        // has no time limit and the event is ours, so it only ends with the
        // operation, and Windows does not touch `operation` or the caller's
        // buffer after that.
        unsafe { GetOverlappedResult(self.pipe(), operation, &mut moved, true) }
            .map_err(as_io_error)?;
        Ok(moved as usize)
    }
}

/// The error `std` would have made of it. Its own conversion from a
/// `windows::core::Error` takes the `HRESULT` for a Win32 code and describes
/// some other error.
fn as_io_error(e: windows::core::Error) -> io::Error {
    match WIN32_ERROR::from_error(&e) {
        Some(code) => io::Error::from_raw_os_error(code.0 as i32),
        None => io::Error::other(e),
    }
}

fn is(error: &io::Error, code: WIN32_ERROR) -> bool {
    error.raw_os_error() == Some(code.0 as i32)
}

/// What a read fails with when the other end is gone, as opposed to when the
/// read itself went wrong.
const PIPE_IS_GONE: [WIN32_ERROR; 3] = [ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED];

/// The other end leaving is how a connection normally ends, so it is the end of
/// the stream and not an error. Everything else stays an error: a failure that
/// is dressed up as a clean end is one that nobody can ever find.
fn end_of_stream_or_error(e: io::Error) -> io::Result<usize> {
    if PIPE_IS_GONE.iter().any(|gone| is(&e, *gone)) { Ok(0) } else { Err(e) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::ERROR_INVALID_HANDLE;

    #[test]
    fn only_a_gone_pipe_is_the_end_of_the_stream() {
        for gone in PIPE_IS_GONE {
            let result = end_of_stream_or_error(as_io_error(gone.into()));
            assert!(matches!(result, Ok(0)), "{gone:?}: {result:?}");
        }
        let result = end_of_stream_or_error(as_io_error(ERROR_INVALID_HANDLE.into()));
        assert!(result.is_err(), "a read that went wrong is not somebody who left");
    }

    /// What a window shows when a request could not be sent.
    #[test]
    fn an_error_says_what_windows_said() {
        let error = as_io_error(ERROR_BROKEN_PIPE.into());
        assert_eq!(error.raw_os_error(), Some(109));
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }
}
