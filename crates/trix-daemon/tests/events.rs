//! What `pipe.rs` tells a client unasked: at once, even if the client never sends
//! a byte, after the answer to a request that caused it, and only for as long as
//! somebody reads it. Only a real pipe shows any of that.

use std::io::{BufRead as _, BufReader, Write as _};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use trix_daemon::clients::{Clients, OUTBOUND_QUEUE_DEPTH};
use trix_daemon::pipe::{self, ClientHandler, Lane};
use trix_proto::{Event, Request, Response};

/// Registers connections in a real [`Clients`] registry — the production
/// broadcast path — and announces each registration so the test can broadcast
/// only once the server has actually taken the client on.
struct EventHandler {
    clients: Clients,
    connected: Sender<u64>,
}

impl ClientHandler for EventHandler {
    fn client_connected(&self, out: SyncSender<String>) -> u64 {
        let id = self.clients.register(out);
        let _ = self.connected.send(id);
        id
    }

    fn client_disconnected(&self, client: u64) {
        self.clients.unregister(client);
    }

    /// Every request changes something that all clients are told about, as
    /// `config.set` does.
    fn dispatch(&self, _client: u64, request: &Request) -> Response {
        self.clients.broadcast(&Event::new("config_changed", Value::Null));
        Response::ok(request.id, Value::Null)
    }

    fn takes_long(&self, _request: &Request) -> Option<Lane> {
        None
    }

    /// Forwarded to the registry, exactly as the production handler
    /// (`dispatch.rs`'s `impl ClientHandler for Daemon`) does.
    ///
    /// This handler is the one place in the test suite that drives a *real*
    /// `Clients`, and until `eviction_flag` became a required method it had
    /// silently inherited the `None` default — so its registry could evict a
    /// client's entry while the connection stayed open forever, event-deaf.
    /// Returning `None` here would have satisfied the compiler and preserved
    /// that hole; forwarding is what makes this harness match the thing it is
    /// standing in for.
    fn eviction_flag(&self, client: u64) -> Option<Arc<AtomicBool>> {
        self.clients.eviction_flag(client)
    }
}

/// Serves on a private name and connects one client to it.
///
/// Not `pipe::PIPE_NAME`: binding the real production pipe here would race an
/// actually-running `trix-daemon.exe` for `FILE_FLAG_FIRST_PIPE_INSTANCE` and,
/// if that daemon won, a test would silently exercise its already-built binary
/// instead of this crate's code — passing either way. The pid also keeps this
/// from colliding with the other test binaries under a parallel runner.
fn one_client(test: &str) -> (Arc<EventHandler>, u64, std::fs::File) {
    let name = format!(r"\\.\pipe\trix-events-{test}-test-{}", std::process::id());

    // `serve_at` only returns on error — it loops forever on success — so
    // anything arriving on `failed` always means the bind/serve failed.
    // Sending it turns that failure into a loud assertion instead of a silent
    // fallthrough to whatever else happens to be listening on the name.
    let (failure, failed) = channel::<anyhow::Error>();
    let (connected_tx, connected) = channel::<u64>();
    let handler = Arc::new(EventHandler { clients: Clients::default(), connected: connected_tx });

    let serve_name = name.clone();
    let serve_handler = Arc::clone(&handler);
    // The test process exiting tears this thread down; there is nothing to join.
    std::thread::spawn(move || {
        if let Err(e) = pipe::serve_at(&serve_name, serve_handler) {
            let _ = failure.send(e);
        }
    });

    let client = connect_client(&name, &failed);
    // Wait for the *server* to have registered the connection. Opening the file
    // only proves the client end exists; broadcasting before `client_connected`
    // ran would send to an empty registry and prove nothing.
    let id = connected
        .recv_timeout(Duration::from_secs(5))
        .expect("the server should register the connection");
    (handler, id, client)
}

/// Connects a client to `name`, retrying briefly while the background thread
/// reaches its first `CreateNamedPipeW`. Polls `serve_failure` on every retry
/// so a bind failure is reported directly instead of as a generic timeout.
/// Same shape as `over_cap_error_survives_close.rs`'s helper.
fn connect_client(name: &str, serve_failure: &Receiver<anyhow::Error>) -> std::fs::File {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(name) {
            Ok(file) => return file,
            Err(_) if Instant::now() < deadline => {
                if let Ok(e) = serve_failure.try_recv() {
                    panic!("pipe::serve_at({name:?}) failed: {e:#}");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("could not connect to {name}: {e}"),
        }
    }
}

/// The lines the client gets, read on a thread of its own so that one that never
/// comes is a timeout and does not hang the suite. The channel ends when the
/// connection does.
fn lines_of(client: std::fs::File) -> Receiver<String> {
    let (line_tx, lines) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(client).lines().map_while(Result::ok) {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    lines
}

/// This is why an answer and an event are written by two threads: the one that
/// answers is waiting for a request that an idle window has no reason to send.
/// Spec §4.4 wants `clip_saved` to arrive all the same.
#[test]
fn an_idle_client_that_never_sends_a_request_still_receives_an_event() {
    let (handler, _, client) = one_client("idle");
    let lines = lines_of(client);

    // The client has not written a single byte, and never will.
    handler.clients.broadcast(&Event::new("clip_saved", Value::Null));

    let text = lines
        .recv_timeout(Duration::from_secs(2))
        .expect("an idle client must receive a broadcast without sending a request first");
    // Asserted on the decoded `event` field rather than the raw bytes: this
    // test is about delivery, not about JSON key order.
    let event: Event = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("event line did not decode as JSON: {e}\nline: {text}"));
    assert_eq!(event.event, "clip_saved");
}

/// The order clients are used to. An answer says what things are like now; an
/// event that overtook it would be applied first and then be undone by it.
#[test]
fn an_event_that_a_request_causes_comes_after_the_answer() {
    let (_handler, _, client) = one_client("order");
    let mut asks = client.try_clone().expect("a second handle");
    let mut hears = BufReader::new(client);

    // Often, because the wrong order would not show up every time.
    for id in 1..=200u64 {
        asks.write_all(format!("{{\"id\":{id},\"cmd\":\"config.set\"}}\n").as_bytes())
            .expect("ask");
        let mut read = || {
            let mut line = String::new();
            hears.read_line(&mut line).expect("the recorder is still there");
            serde_json::from_str::<Value>(&line).expect("a line is JSON")
        };
        let (first, second) = (read(), read());
        assert_eq!(first["id"], json!(id), "the answer comes first: {first} {second}");
        let caused = &second["event"];
        assert_eq!(caused, &json!("config_changed"), "then what it caused: {first} {second}");
    }
}

/// Dropping a client that does not read keeps the recorder's memory bounded.
/// The client must also learn of it, or it would go on as a window that looks
/// fine and never hears of another clip.
#[test]
fn a_client_that_was_given_up_on_is_disconnected_once_it_reads_again() {
    let (handler, id, client) = one_client("evicted");

    // Large enough to fill the pipe after a few dozen, then the queue.
    let event = Event::new("stats", json!({ "filler": "x".repeat(1024) }));
    let mut sent = 0;
    while handler.clients.eviction_flag(id).is_some() {
        handler.clients.broadcast(&event);
        sent += 1;
        assert!(sent < 10 * OUTBOUND_QUEUE_DEPTH, "nobody reads, so this has to end");
    }

    // The window comes back. It never sends anything, so the recorder is waiting
    // for a request at this moment, and has to give that up as well.
    let lines = lines_of(client);
    let mut heard = 0;
    let ended = loop {
        match lines.recv_timeout(Duration::from_secs(5)) {
            Ok(line) => {
                serde_json::from_str::<Event>(&line).expect("no line is cut off");
                heard += 1;
            }
            Err(e) => break e,
        }
    };
    assert_eq!(ended, std::sync::mpsc::RecvTimeoutError::Disconnected, "still connected");
    assert!(heard < sent, "the backlog of a client that was given up on is not sent");
}
