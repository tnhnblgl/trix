//! The control socket: `\\.\pipe\trix-control`.
//!
//! A named pipe rather than a localhost TCP socket because a listening port is
//! reachable by any local process — including any web page the user has open —
//! while pipe ACLs give real per-user isolation for free. The accepted tradeoff
//! is that a plain browser page cannot be a Trix UI; anything with a runtime
//! connects to a named pipe in one line. See spec §4.1.

use std::io::{BufReader, Read, Write};
use std::os::windows::io::{FromRawHandle as _, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{Scope, ScopedJoinHandle};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use trix_pipe::{ReadHalf, WriteHalf};
use trix_proto::{MAX_LINE_BYTES, RESERVED_ID, Response, decode_request, encode_line};
use windows::Win32::Foundation::{HANDLE, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{HSTRING, PWSTR};

/// The control socket's well-known name. Part of the published protocol.
pub const PIPE_NAME: &str = r"\\.\pipe\trix-control";

const PIPE_BUFFER_BYTES: u32 = 64 * 1024;

/// The pipe mode word every instance is created with.
///
/// Hoisted out of the [`CreateNamedPipeW`] call so that
/// `PIPE_REJECT_REMOTE_CLIENTS` — half of the transport's security story, and a
/// binding constraint of spec §4.1 — is something a test can assert on. Unlike
/// the DACL it cannot be read back off a live handle, so a named constant is
/// the only place the claim can be pinned; see
/// `the_pipe_mode_rejects_remote_clients` below, which fails the day someone
/// edits these flags.
const PIPE_MODE: windows::Win32::System::Pipes::NAMED_PIPE_MODE =
    windows::Win32::System::Pipes::NAMED_PIPE_MODE(
        PIPE_TYPE_BYTE.0 | PIPE_READMODE_BYTE.0 | PIPE_WAIT.0 | PIPE_REJECT_REMOTE_CLIENTS.0,
    );

/// How long the accept loop waits before retrying after a failure that is not
/// the first-instance bind. Long enough that a persistently failing
/// `CreateNamedPipeW`/`ConnectNamedPipe` cannot spin a core at 100% emitting a
/// `warn!` per iteration, short enough that a UI reconnecting after a transient
/// blip does not notice.
const ACCEPT_RETRY_MS: u64 = 250;

/// `D:P` — a *protected* DACL, so it does not inherit the permissive default —
/// carrying one ACE granting `GA` (all access) to this user and nobody else.
fn sddl_for(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

/// The current process token's user SID in string form (`S-1-5-21-…`).
fn current_user_sid_string() -> Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .context("OpenProcessToken")?;
        // Closes it, however this ends.
        let _token = OwnedHandle::from_raw_handle(token.0.cast());

        let mut needed = 0u32;
        // First call is expected to fail with ERROR_INSUFFICIENT_BUFFER; it is
        // how the required size is learned.
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if needed == 0 {
            bail!("GetTokenInformation reported a zero-length TokenUser");
        }
        let mut buffer = vec![0u8; needed as usize];
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
        .context("GetTokenInformation(TokenUser)")?;

        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut sid_string = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid_string).context("ConvertSidToStringSidW")?;
        // Freed unconditionally, before the `?` below propagates any error —
        // otherwise a `to_string` failure would return without ever freeing
        // the string `ConvertSidToStringSidW` allocated.
        let owned = sid_string.to_string().context("SID string was not valid UTF-16");
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(sid_string.0.cast())));
        owned
    }
}

/// A `PSECURITY_DESCRIPTOR` allocated by `Convert…W`, freed on drop.
struct LocalSecurityDescriptor(PSECURITY_DESCRIPTOR);

impl Drop for LocalSecurityDescriptor {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(self.0.0)));
        }
    }
}

fn user_only_security_descriptor() -> Result<LocalSecurityDescriptor> {
    let sid = current_user_sid_string()?;
    let sddl = HSTRING::from(sddl_for(&sid));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &sddl,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .context("ConvertStringSecurityDescriptorToSecurityDescriptorW")?;
    }
    Ok(LocalSecurityDescriptor(descriptor))
}

/// Creates one pipe instance. `first` adds `FILE_FLAG_FIRST_PIPE_INSTANCE`,
/// which is how a second daemon is refused: the flag fails if the name already
/// has an instance.
fn create_instance(
    name: &str,
    security: &LocalSecurityDescriptor,
    first: bool,
) -> Result<OwnedHandle> {
    // `CreateNamedPipeW`'s last parameter is `Option<*const SECURITY_ATTRIBUTES>`
    // (a borrow, not an out-param), so `attributes` is never mutated after
    // construction — no `mut` binding, matching the project's zero-warnings bar.
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.0.0,
        bInheritHandle: false.into(),
    };
    // Overlapped, so that a client can be told something while its next request
    // is being waited for. `trix-pipe` has the long version.
    let open_mode = PIPE_ACCESS_DUPLEX
        | FILE_FLAG_OVERLAPPED
        | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { Default::default() };

    let handle = unsafe {
        CreateNamedPipeW(
            &HSTRING::from(name),
            open_mode,
            PIPE_MODE,
            PIPE_UNLIMITED_INSTANCES,
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            0,
            Some(&attributes as *const _),
        )
    };
    if handle.is_invalid() {
        // `windows::core::Error::from_win32` does not exist on this crate
        // version (0.62's `Error` only has `from_thread`/`from_hresult`;
        // `from_win32` lives on `HRESULT`, not `Error`) — `from_thread` reads
        // the same `GetLastError()` value `CreateNamedPipeW` just set.
        let error = windows::core::Error::from_thread();
        if first {
            bail!(
                "could not create {name} ({error}) — another trix daemon is \
                 probably already running"
            );
        }
        return Err(anyhow!("CreateNamedPipeW: {error}"));
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0.cast()) })
}

/// Why a read ended.
#[derive(Debug)]
pub enum LineError {
    /// The client sent more than [`MAX_LINE_BYTES`] without a newline.
    TooLong,
    Io(std::io::Error),
}

/// Reads one `\n`-terminated line, refusing to buffer past the cap.
///
/// `std::io::BufRead::read_line` grows without bound, which would let one
/// client that opens the pipe and never sends a newline exhaust the daemon's
/// memory.
pub fn read_line_capped<R: Read>(source: &mut R, line: &mut String) -> Result<bool, LineError> {
    line.clear();
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match source.read(&mut byte) {
            Ok(0) => {
                if bytes.is_empty() {
                    return Ok(false); // clean EOF
                }
                break; // final line without a trailing newline
            }
            Ok(_) => {
                if byte[0] == b'\n' {
                    break;
                }
                if bytes.len() >= MAX_LINE_BYTES {
                    return Err(LineError::TooLong);
                }
                bytes.push(byte[0]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(LineError::Io(e)),
        }
    }
    // A lone \r from a CRLF-writing client is not part of the JSON.
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    *line = String::from_utf8_lossy(&bytes).into_owned();
    Ok(true)
}

/// A claimed pipe name.
///
/// Claiming it and answering on it are two steps, because claiming is also how a
/// second recorder is refused (`FILE_FLAG_FIRST_PIPE_INSTANCE`), and that has to
/// be settled before a recorder shows a tray icon or takes the hotkeys. A client
/// that connects in between is kept waiting, not turned away.
pub struct Listener {
    name: String,
    security: LocalSecurityDescriptor,
    first: OwnedHandle,
}

impl Listener {
    /// Claims `name`, or fails if somebody has it. Anything but [`PIPE_NAME`] is
    /// for tests.
    pub fn bind(name: &str) -> Result<Self> {
        let security = user_only_security_descriptor()?;
        let first = create_instance(name, &security, true)?;
        tracing::info!("listening on {name}");
        Ok(Self { name: name.to_string(), security, first })
    }

    /// Accepts clients forever, handing each to `handler` on threads of its own.
    ///
    /// Two threads per client, which sleep almost all of the time: a control
    /// socket sees a handful of connections.
    pub fn serve<H>(self, handler: Arc<H>) -> !
    where
        H: ClientHandler + Send + Sync + 'static,
    {
        let Self { name, security, first } = self;
        accept_forever(&name, &security, first, handler)
    }
}

/// [`Listener::bind`] and [`Listener::serve`] in one, for tests with a pipe name
/// of their own.
pub fn serve_at<H>(name: &str, handler: Arc<H>) -> Result<()>
where
    H: ClientHandler + Send + Sync + 'static,
{
    Listener::bind(name)?.serve(handler)
}

fn accept_forever<H>(
    name: &str,
    security: &LocalSecurityDescriptor,
    first: OwnedHandle,
    handler: Arc<H>,
) -> !
where
    H: ClientHandler + Send + Sync + 'static,
{
    let mut first = Some(first);
    let retry = Duration::from_millis(ACCEPT_RETRY_MS);
    loop {
        // A failure here is transient by nature — handle exhaustion, nonpaged
        // pool pressure — and giving up over it would end a process that may be
        // holding a live replay ring. Losing the user's next clip because one
        // `CreateNamedPipeW` blipped is not a trade worth making; log it, wait,
        // and try again.
        let next = first.take().map_or_else(|| create_instance(name, security, false), Ok);
        let instance = match next {
            Ok(instance) => instance,
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "could not create a pipe instance, retrying");
                std::thread::sleep(retry);
                continue;
            }
        };

        if let Err(e) = trix_pipe::accept(&instance) {
            // The same sleep closes the other half of the problem: without it,
            // a persistently failing `accept` spins this loop at full CPU
            // emitting one `warn!` per iteration.
            tracing::warn!(error = %e, "could not wait for a client, retrying");
            std::thread::sleep(retry);
            continue;
        }

        // The earliest point at which a real client has actually reached the
        // daemon over the pipe, as opposed to a process merely having
        // started. In a log it tells "the window opened and connected" apart
        // from "the window opened and nothing loaded".
        tracing::info!("client connected");

        let handler = Arc::clone(&handler);
        let spawned = std::thread::Builder::new().name("trix-client".into()).spawn(move || {
            if let Err(e) = serve_one(instance, &*handler) {
                tracing::debug!(error = %format!("{e:#}"), "client session ended");
            }
        });
        // Same reasoning as the `create_instance` failure above: a thread that
        // cannot be spawned is one client that does not get served, not a
        // reason to kill an armed capture. The closure — and with it this pipe
        // instance's handle — is dropped by the failed `spawn`, so the instance
        // is closed rather than leaked.
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "could not spawn a client thread, dropping the connection");
            std::thread::sleep(retry);
        }
    }
}

/// What a request that takes long has to wait for. Two of a client that wait for
/// the same are answered one after the other. A clip is not saved later because
/// the internet is slow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Recorder,
    Internet,
}

/// What the transport needs from the daemon: turn one request into one
/// response, and learn each client's id so events can be routed to it.
pub trait ClientHandler {
    /// The queue is a `SyncSender`, not a `Sender`: it is bounded, and a
    /// broadcast that overflows it drops the client rather than the daemon's
    /// memory. See [`crate::clients::OUTBOUND_QUEUE_DEPTH`].
    fn client_connected(&self, out: std::sync::mpsc::SyncSender<String>) -> u64;
    /// Has to let go of the queue, if that has not happened yet. The thread that
    /// writes what is in it ends with it.
    fn client_disconnected(&self, client: u64);
    fn dispatch(&self, client: u64, request: &trix_proto::Request) -> trix_proto::Response;

    /// What this request waits for, if `dispatch` may need seconds for it, or
    /// minutes. Other requests of the same client are then answered beside it.
    fn takes_long(&self, request: &trix_proto::Request) -> Option<Lane>;

    /// This client's eviction flag, if the handler keeps one. Set by the
    /// registry when a broadcast overflows the client's queue and its entry is
    /// dropped (`clients::Clients::send_to`), and looked at by [`serve_one`] so
    /// the *connection* ends too.
    ///
    /// Without it, eviction stops the daemon's memory growing and nothing
    /// else: the socket stays open, requests are answered again as soon as the
    /// client reads again, and it is permanently event-deaf and
    /// never told why. A UI that stalled for a moment would come back
    /// answering `status` correctly while silently missing every `clip_saved`.
    /// A closed connection is the honest outcome — the client sees the
    /// disconnect and reconnects.
    ///
    /// Deliberately *not* defaulted, though it was when it was introduced. A
    /// `{ None }` default made this method optional to implement, and a handler
    /// that omitted it got half a feature with no compile error and no test
    /// failure: eviction would stop the daemon's memory growing and leave the
    /// socket open forever, event-deaf. That was not hypothetical — the
    /// `EventHandler` in `tests/events.rs` drives a *real* [`crate::clients::Clients`]
    /// registry and had inherited exactly that hole. Requiring the method makes
    /// the compiler catch the next one, which is precisely what the default was
    /// hiding. A handler that genuinely never evicts returns `None` explicitly,
    /// which costs it one line and says so out loud.
    fn eviction_flag(&self, client: u64) -> Option<Arc<AtomicBool>>;
}

/// One connected client, served by two threads: this one answers its requests,
/// the other one tells it what happens meanwhile (`Clients::broadcast`).
///
/// While a request is being worked on, nothing else is written. An event that
/// the request causes therefore comes after the answer, which is the order
/// clients are used to from the single thread that did both until 2.0.
///
/// Except for what [takes long](ClientHandler::takes_long). That gets a thread
/// for as long as it takes, and what is asked or happens meanwhile is not held
/// up, the events that it causes itself included. A window has it start the
/// recording as soon as it opens, and would otherwise be empty until that runs.
///
/// A client that sends half a line and then nothing is waited for without end.
/// [`MAX_LINE_BYTES`] bounds the memory that can cost, nothing bounds the time.
/// The failure is self-inflicted, it costs two sleeping threads, and nobody but
/// that client notices.
fn serve_one<H: ClientHandler + Sync>(pipe: OwnedHandle, handler: &H) -> Result<()> {
    // Before `client_connected`: if this fails, nothing would ever call
    // `client_disconnected`, and the registry would keep an entry for a
    // connection that never started.
    let (read, write) = trix_pipe::split(pipe).context("splitting the pipe")?;
    let (out, events) = sync_channel(crate::clients::OUTBOUND_QUEUE_DEPTH);
    let client = handler.client_connected(out);
    let session = &Session {
        client,
        writer: Mutex::new(write),
        // Taken once, right after registration, while the entry certainly
        // exists — eviction drops that entry, so asking later could not find it.
        evicted: handler.eviction_flag(client),
        over: AtomicBool::new(false),
    };

    std::thread::scope(|scope| {
        let telling = std::thread::Builder::new()
            .name("trix-client-events".into())
            .spawn_scoped(scope, move || session.tell(events));
        if telling.is_ok() {
            session.answer(read, handler, scope);
        }
        session.over.store(true, Ordering::Release);
        // The end of the queue is the end of the other thread.
        handler.client_disconnected(client);
        telling.map(drop).context("starting the thread that writes events")
    })
    // Deliberately no `DisconnectNamedPipe` here. It is documented to discard
    // what the client has not read yet, and that includes the one answer this
    // design most wants a client to receive before the connection ends, the
    // `LineError::TooLong` diagnostic. Closing the pipe leaves those bytes for
    // the client, which then sees a clean end-of-stream once it has read them.
}

struct Session {
    client: u64,
    writer: Mutex<WriteHalf>,
    evicted: Option<Arc<AtomicBool>>,
    /// No more requests are read.
    over: AtomicBool,
}

impl Session {
    /// Reads requests and answers them, one after the other, until the client
    /// leaves or is given up on. What takes long is answered on threads in
    /// `scope`, one after the other in each [`Lane`].
    fn answer<'scope, H: ClientHandler + Sync>(
        &'scope self,
        read: ReadHalf,
        handler: &'scope H,
        scope: &'scope Scope<'scope, '_>,
    ) {
        let mut reader = BufReader::new(read);
        let mut line = String::new();
        let mut last_recorder: Option<ScopedJoinHandle<'scope, ()>> = None;
        let mut last_internet = None;
        while !self.is_evicted() {
            match read_line_capped(&mut reader, &mut line) {
                Ok(false) => break, // clean EOF
                Ok(true) => {}
                Err(LineError::TooLong) => {
                    // The one case where a bad line does close the connection:
                    // past the cap the remaining bytes cannot be resynchronized
                    // to a frame boundary, so there is nothing to recover to.
                    let problem = format!("line exceeded {MAX_LINE_BYTES} bytes");
                    let _ = say(&mut self.writer(), &Response::err(RESERVED_ID, problem));
                    break;
                }
                Err(LineError::Io(e)) => {
                    tracing::debug!(client = self.client, error = %e, "client read failed");
                    break;
                }
            }

            if line.trim().is_empty() {
                continue; // a blank keepalive line is not a request
            }

            let request = decode_request(&line);
            if let Ok(request) = &request
                && let Some(lane) = handler.takes_long(request)
            {
                let last_long = match lane {
                    Lane::Recorder => &mut last_recorder,
                    Lane::Internet => &mut last_internet,
                };
                let (request, before) = (request.clone(), last_long.take());
                let work = move || {
                    if let Some(before) = before {
                        let _ = before.join();
                    }
                    let response = handler.dispatch(self.client, &request);
                    // If the client is gone, the thread that reads notices.
                    let _ = say(&mut self.writer(), &response);
                };
                let thread = std::thread::Builder::new().name("trix-client-long".into());
                if let Ok(started) = thread.spawn_scoped(scope, work) {
                    *last_long = Some(started);
                    continue;
                }
            }

            // From here until the answer is out, events wait.
            let mut writer = self.writer();
            let response = match request {
                Ok(request) => handler.dispatch(self.client, &request),
                // No id could be recovered, so the reply carries the reserved one.
                Err(e) => Response::err(RESERVED_ID, e),
            };
            if say(&mut writer, &response).is_err() {
                break;
            }
        }
    }

    /// Writes what is queued for the client as it comes, until the queue ends.
    fn tell(&self, events: Receiver<String>) {
        for event in events {
            // What is left in the queue then is a backlog for a client that has
            // been given up on.
            if self.is_evicted() {
                break;
            }
            // The client is gone, which the other thread notices by itself.
            if self.writer().write_all(event.as_bytes()).is_err() {
                return;
            }
        }
        // Ending the connection is what makes eviction visible to the client: it
        // has started to read again, or this would not be reached, sees the
        // disconnect and reconnects. More than once, because the other thread
        // may be just about to start the read that has to be interrupted.
        while self.is_evicted() && !self.over.load(Ordering::Acquire) {
            tracing::debug!(client = self.client, "closing an evicted client's connection");
            self.writer().interrupt_read();
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Given up on for not reading its events (see [`ClientHandler::eviction_flag`]).
    fn is_evicted(&self) -> bool {
        self.evicted.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire))
    }

    fn writer(&self) -> MutexGuard<'_, WriteHalf> {
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn say(writer: &mut WriteHalf, response: &Response) -> std::io::Result<()> {
    match encode_line(response) {
        Ok(text) => writer.write_all(text.as_bytes()),
        Err(e) => {
            tracing::error!(error = %e, "could not serialize a response");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pipe name is part of the published protocol — third-party UIs hard
    /// code it. It does not get to drift.
    #[test]
    fn pipe_name_is_the_published_one() {
        assert_eq!(PIPE_NAME, r"\\.\pipe\trix-control");
    }

    /// The SDDL *string builder*, and only that. Kept because the literal is
    /// the published form, but note what it does not say: nothing here proves
    /// the string ever reaches a pipe. That claim belongs to
    /// `the_live_pipe_carries_the_user_only_dacl` below, which is the test that
    /// fails if the security attributes are dropped from `CreateNamedPipeW`.
    #[test]
    fn the_security_descriptor_grants_only_this_user() {
        let sid = current_user_sid_string().expect("current user must have a SID");
        assert!(sid.starts_with("S-1-"), "unexpected SID form: {sid}");
        assert_eq!(sddl_for(&sid), format!("D:P(A;;GA;;;{sid})"));
    }

    /// The DACL as the kernel actually holds it, read back off a live pipe.
    ///
    /// This exists because the string-builder test above is a tautology with
    /// respect to the thing that matters. Replace `Some(&attributes as *const
    /// _)` in `create_instance` with `None` and that test — and every other
    /// test in the workspace — stays green while the pipe silently inherits the
    /// permissive default DACL, which for a named pipe grants read access to
    /// Everyone and to the anonymous account. Spec §4.1 makes the user-only
    /// DACL a binding constraint; hand verification does not survive the next
    /// refactor, so the constraint needs a test that can fail.
    ///
    /// Binds a pid-private name rather than the live [`PIPE_NAME`], for the
    /// same reason [`serve_at`] exists: running the suite must not fight a
    /// daemon that is already serving the real socket.
    ///
    /// What is asserted is deliberately not the exact ACE text. `GA`
    /// (`GENERIC_ALL`) is mapped to the object type's specific rights when the
    /// descriptor is applied, so the rights field comes back as a hex mask
    /// rather than the `GA` that went in — asserting on it would pin an
    /// implementation detail of the kernel's generic mapping. The three things
    /// asserted are the three the security argument actually rests on: the DACL
    /// is *protected* (`D:P`, so it did not inherit anything), it names this
    /// user, and it contains exactly one allow ACE and no deny ACEs — so there
    /// is nobody else on it.
    /// The DACL of `descriptor` as SDDL text.
    ///
    /// Note what this renderer does with well-known accounts: it substitutes
    /// SDDL's two-letter aliases for their SIDs, so a pipe belonging to the
    /// built-in Administrator reads `D:P(A;;FA;;;LA)` rather than naming
    /// `S-1-5-21-…-500`. That is not a detail worth asserting either way, so
    /// both sides of the comparison in the test below are put through here and
    /// neither is compared against a SID in string form.
    fn dacl_sddl(descriptor: &LocalSecurityDescriptor) -> String {
        use windows::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
        use windows::Win32::Security::DACL_SECURITY_INFORMATION;

        let mut text = PWSTR::null();
        unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.0,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                None,
            )
            .expect("converting a descriptor to SDDL");
        }
        let sddl = unsafe { text.to_string() }.expect("the SDDL is valid UTF-16");
        unsafe {
            let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(text.0.cast())));
        }
        sddl
    }

    /// The trustee of a one-ACE DACL: what follows the last `;`, without the
    /// closing parenthesis. `D:P(A;;FA;;;LA)` gives `LA`. Only meaningful
    /// where the ACE count is asserted, which is why its one caller does that.
    fn trustee_of(sddl: &str) -> &str {
        sddl.rsplit(';').next().unwrap_or_default().trim_end_matches(')')
    }

    #[test]
    fn the_live_pipe_carries_the_user_only_dacl() {
        use std::os::windows::io::AsRawHandle as _;
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
        use windows::Win32::Security::DACL_SECURITY_INFORMATION;

        let sid = current_user_sid_string().expect("current user must have a SID");
        let security = user_only_security_descriptor().expect("building the descriptor");
        let name = format!(r"\\.\pipe\trix-dacl-test-{}", std::process::id());
        let instance = create_instance(&name, &security, false).expect("binding the test pipe");

        // The descriptor the kernel hands back is its own allocation, freed
        // with `LocalFree` — hence the guard type, which also covers the early
        // return an assertion failure would take.
        let mut live = PSECURITY_DESCRIPTOR::default();
        let status = unsafe {
            GetSecurityInfo(
                HANDLE(instance.as_raw_handle().cast()),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                Some(&mut live),
            )
        };
        assert_eq!(status, ERROR_SUCCESS, "GetSecurityInfo on the live pipe failed: {status:?}");
        let live = LocalSecurityDescriptor(live);

        let sddl = dacl_sddl(&live);

        assert!(
            sddl.starts_with("D:P"),
            "the live DACL is not protected, so it inherited a default: {sddl}"
        );
        // Both sides through the same renderer, for the reason given on
        // `dacl_sddl`: comparing the live text against the numeric SID passes
        // on a developer machine and fails on a runner logged in as the
        // built-in Administrator, where `LA` and the SID are the same account.
        let expected = dacl_sddl(&security);
        assert_eq!(
            trustee_of(&sddl),
            trustee_of(&expected),
            "the live DACL does not name this user ({sid}): {sddl}"
        );
        assert_eq!(
            sddl.matches("(A;").count(),
            1,
            "the live DACL grants access to somebody other than this user: {sddl}"
        );
        assert_eq!(
            sddl.matches("(D;").count(),
            0,
            "the live DACL carries a deny ACE, which this descriptor never builds: {sddl}"
        );
    }

    /// `PIPE_REJECT_REMOTE_CLIENTS` is the other half of spec §4.1's transport
    /// constraint, and unlike the DACL it cannot be read back off a handle —
    /// which is exactly why the mode word is a named constant. Asserting on
    /// [`PIPE_MODE`] is not a tautology the way asserting on `sddl_for` was:
    /// `create_instance` passes this same constant to `CreateNamedPipeW`, so
    /// there is one definition and no second copy to drift from.
    #[test]
    fn the_pipe_mode_rejects_remote_clients() {
        assert_ne!(
            PIPE_MODE.0 & PIPE_REJECT_REMOTE_CLIENTS.0,
            0,
            "a pipe that accepts remote clients is reachable from off the machine"
        );
        // The other three names in the word contribute no bits at all:
        // `PIPE_TYPE_BYTE`, `PIPE_READMODE_BYTE` and `PIPE_WAIT` are Win32's
        // defaults and are literally zero — it is their opposites
        // (`PIPE_TYPE_MESSAGE`, `PIPE_READMODE_MESSAGE`, `PIPE_NOWAIT`) that
        // carry bits. So `PIPE_MODE & PIPE_WAIT != 0` would be a *false*
        // assertion, and the true claim is that none of those opposites is
        // set. Pinning the whole word says exactly that, and fails either way:
        // drop `PIPE_REJECT_REMOTE_CLIENTS` and it fails, add message framing
        // or non-blocking I/O — both of which `serve_one` is not written for —
        // and it fails too.
        assert_eq!(
            PIPE_MODE.0, PIPE_REJECT_REMOTE_CLIENTS.0,
            "the mode word changed; the session loop assumes a blocking byte stream (spec §4.1)"
        );
    }

    /// Two recorders would record twice and show two tray icons. The second one
    /// has to be refused before it shows anything, so a name is taken from the
    /// moment it is claimed, not from the first client on.
    #[test]
    fn a_claimed_name_is_refused_to_the_next_recorder() {
        let name = format!(r"\\.\pipe\trix-test-claimed-{}", std::process::id());
        let first = Listener::bind(&name).expect("nobody has it yet");
        assert!(Listener::bind(&name).is_err(), "a second recorder would have started");
        drop(first);
        assert!(Listener::bind(&name).is_ok(), "it is free once the first one is gone");
    }

    #[test]
    fn a_line_longer_than_the_cap_is_refused_rather_than_buffered() {
        let mut source = std::io::Cursor::new(vec![b'x'; MAX_LINE_BYTES + 10]);
        let mut line = String::new();
        let result = read_line_capped(&mut source, &mut line);
        assert!(matches!(result, Err(LineError::TooLong)));
    }

    #[test]
    fn a_short_line_reads_back_without_its_newline() {
        let mut source = std::io::Cursor::new(b"{\"id\":1}\n".to_vec());
        let mut line = String::new();
        assert!(matches!(read_line_capped(&mut source, &mut line), Ok(true)));
        assert_eq!(line, r#"{"id":1}"#);
    }
}
