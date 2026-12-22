//! Two ends of a real pipe, each with a name of its own so that a running Trix
//! is left alone.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use trix_pipe::{ReadHalf, WriteHalf, accept, open, split};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    PeekNamedPipe,
};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
use windows::core::HSTRING;

/// For something that must happen. If this runs out the pipe is stuck, not slow.
const WAIT: Duration = Duration::from_secs(5);

/// Long enough that a thread that was just started is waiting for the pipe by
/// then. Both ends are in that state almost all of the time.
const PARKED: Duration = Duration::from_millis(200);

fn name(test: &str) -> String {
    format!(r"\\.\pipe\trix-pipe-{test}-{}", std::process::id())
}

/// The recorder's end, created the way the recorder creates it, apart from who
/// is allowed to open it.
fn create(name: &str) -> OwnedHandle {
    let pipe = unsafe {
        CreateNamedPipeW(
            &HSTRING::from(name),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            64 * 1024,
            64 * 1024,
            0,
            None,
        )
    };
    assert!(!pipe.is_invalid(), "{}", windows::core::Error::from_thread());
    unsafe { OwnedHandle::from_raw_handle(pipe.0.cast()) }
}

/// The window's end and the recorder's, connected.
fn both_ends(test: &str) -> [(ReadHalf, WriteHalf); 2] {
    let name = name(test);
    let pipe = create(&name);
    let window = open(&name).expect("the pipe is there");
    accept(&pipe).expect("the window is there");
    [window, split(pipe).expect("the recorder's halves")]
}

/// Reads once, on a thread of its own, and hands the half back.
fn read_once(mut half: ReadHalf) -> Receiver<(std::io::Result<String>, ReadHalf)> {
    let (tell, told) = mpsc::channel();
    thread::spawn(move || {
        let mut buffer = [0; 64];
        let read = half.read(&mut buffer);
        let _ = tell.send((read.map(|n| String::from_utf8_lossy(&buffer[..n]).into_owned()), half));
    });
    told
}

/// Writes on a thread of its own, because a write that gets stuck is what could
/// go wrong here. Hands the pipe back, so that it stays open.
fn write<W: Write + Send + 'static>(mut pipe: W, text: &'static str) -> Receiver<W> {
    let (tell, told) = mpsc::channel();
    thread::spawn(move || {
        if pipe.write_all(text.as_bytes()).is_ok() {
            let _ = tell.send(pipe);
        }
    });
    told
}

/// Why this crate exists. If this ever fails, Windows has stopped lining the two
/// up and a plain `File` would do.
#[test]
fn a_plain_file_holds_a_write_behind_a_read() {
    let name = name("plain");
    let recorder = create(&name);
    let plain = OpenOptions::new().read(true).write(true).open(&name).expect("the pipe is there");
    let mut reading = plain.try_clone().expect("a second handle");
    let reader = thread::spawn(move || reading.read(&mut [0; 8]).is_ok());
    thread::sleep(PARKED);

    let written = write(plain, "stuck");

    // Nothing to be patient about: either it gets through at once or never.
    let outcome = written.recv_timeout(Duration::from_millis(750)).map(drop);
    assert_eq!(outcome, Err(RecvTimeoutError::Timeout));
    // A write that did get through and was only slow to say so would look the
    // same up to here.
    let mut arrived = 0;
    let pipe = HANDLE(recorder.as_raw_handle().cast());
    unsafe { PeekNamedPipe(pipe, None, 0, None, Some(&mut arrived), None) }.expect("connected");
    assert_eq!(arrived, 0, "it arrived after all");

    // Lets go of both threads.
    drop(recorder);
    let _ = reader.join();
}

#[test]
fn a_write_gets_through_while_a_read_waits_on_either_end() {
    let [(window_reads, window_writes), (recorder_reads, recorder_writes)] = both_ends("crossed");
    let window_hears = read_once(window_reads);
    let recorder_hears = read_once(recorder_reads);
    thread::sleep(PARKED);

    let window_writes = write(window_writes, "a question").recv_timeout(WAIT);
    let (question, _recorder_reads) = recorder_hears.recv_timeout(WAIT).expect("it arrives");
    assert_eq!(question.expect("the recorder reads it"), "a question");

    let recorder_writes = write(recorder_writes, "an answer").recv_timeout(WAIT);
    let (answer, _window_reads) = window_hears.recv_timeout(WAIT).expect("it arrives");
    assert_eq!(answer.expect("the window reads it"), "an answer");

    assert!(window_writes.is_ok() && recorder_writes.is_ok(), "both writes end");
}

/// An open window and its recorder are little more than two reads that wait, so
/// this is most of what one costs during a game. A thread that really waits does
/// not run at all; one that looks every 25 ms spends millions of cycles a second
/// on it.
#[test]
fn waiting_costs_nothing() {
    let [(mut reads, _writes), recorder] = both_ends("idle");
    let waiting = thread::spawn(move || reads.read(&mut [0; 8]).is_ok());
    thread::sleep(PARKED);

    let before = cycles_of(&waiting);
    thread::sleep(Duration::from_millis(500));
    let spent = cycles_of(&waiting) - before;

    assert!(!waiting.is_finished(), "nothing was written, so it is still waiting");
    // Not zero: Windows may interrupt any thread for reasons of its own.
    assert!(spent < 100_000, "{spent} cycles for half a second of waiting");
    drop(recorder);
}

/// What a thread has done so far, as Windows counts it.
fn cycles_of<T>(thread: &JoinHandle<T>) -> u64 {
    let mut cycles = 0;
    unsafe { QueryThreadCycleTime(HANDLE(thread.as_raw_handle().cast()), &mut cycles) }
        .expect("Windows counts them for every thread");
    cycles
}

/// Every connection ends in the middle of a read.
#[test]
fn a_read_ends_when_the_other_end_leaves() {
    for recorder_stays in [true, false] {
        let mut ends = both_ends(if recorder_stays { "left" } else { "stopped" });
        if recorder_stays {
            ends.reverse();
        }
        let [(reads, _writes), leaving] = ends;
        let reading = read_once(reads);
        thread::sleep(PARKED);

        drop(leaving);

        let (read, _) = reading.recv_timeout(WAIT).expect("the read is still waiting");
        assert_eq!(read.expect("that is no error"), "", "recorder stays: {recorder_stays}");
    }
}

/// What was written before the other end left is not lost.
#[test]
fn the_last_words_still_arrive() {
    let [(mut reads, _writes), (other_reads, mut other_writes)] = both_ends("last");
    other_writes.write_all(b"quitting").expect("there is room for it");
    drop((other_reads, other_writes));

    let mut all = String::new();
    reads.read_to_string(&mut all).expect("then the stream ends");
    assert_eq!(all, "quitting");
}

#[test]
fn a_read_can_be_interrupted() {
    let [(reads, mut writes), (_, mut other_writes)] = both_ends("interrupted");
    let reading = read_once(reads);
    thread::sleep(PARKED);

    writes.interrupt_read();

    let (read, mut reads) = reading.recv_timeout(WAIT).expect("the read is still waiting");
    assert!(read.is_err(), "nothing arrived, and nobody left: {read:?}");
    // The pipe is as good as before.
    other_writes.write_all(b"hello").expect("there is room for it");
    let mut buffer = [0; 5];
    reads.read_exact(&mut buffer).expect("a read that starts afterwards works");
    assert_eq!(&buffer, b"hello");
}

#[test]
fn the_recorder_waits_for_a_window() {
    let name = name("accept");
    let pipe = create(&name);
    let (tell, told) = mpsc::channel();
    thread::spawn(move || tell.send(accept(&pipe).map(|()| pipe)));
    assert!(told.recv_timeout(PARKED).is_err(), "nobody has opened it yet");

    let _window = open(&name).expect("the pipe is there");

    told.recv_timeout(WAIT).expect("it is still waiting").expect("a window came");
}
