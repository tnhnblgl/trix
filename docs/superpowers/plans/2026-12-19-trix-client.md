# Shared Client Implementation Plan (2.0, step 2)

> **For agentic workers:** Use superpowers:executing-plans for inline implementation.

**Goal:** Move everything a Trix window does apart from being a window (finding the recorder, talking to it, starting it, updating Trix) into a library without Tauri, and run today's window on it.
**Architecture:** `trix-client` reports through plain callbacks: one for the recorder (`Notice`), one for an update (`UpdateState`). `trix-ui` keeps a thin layer that passes both on to the webview under the names it already listens to. The native window of step 3 will use the same two callbacks.
**Tech Stack:** Rust 1.100.1, windows-rs 0.62 (5 features), ureq 3, zip 8; Tauri 2 only in `trix-ui`.
**Spec:** docs/superpowers/specs/2026-12-18-trix-native-app-design.md §5, §12 step 2

## Global constraints

- Local branch `feat/native-app`. Commit or push only when the user asks. Nothing ships before 2.0.
- No new dependencies and no version changes. `Cargo.lock` may only gain the new member.
- `trix-client` depends on neither `trix-core` nor `tauri`. `trix-ui` still does not depend on `trix-core`.
- The old window stays as it is: same command names, same event names and payloads, same texts. Svelte code changes in comments only.
- Zero warnings: `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- Release builds abort on panic: no `unwrap`, `json!` or failing index on a path reached by a socket message or by the window.
- No existing test is lost. The one exception: `only_a_gone_pipe_is_reported_as_end_of_stream` ran twice, because the integration test included the file by path; with a library it runs once.
- rustfmt is not part of the 1.100.1 toolchain here; format with `cargo +1.97 fmt`.

Not in this step: the native window, the new logo and tray icon, one program instead of three (steps 3 and 7). Update file names (`trix-ui.exe`, `trix.exe restart-ui`) stay. The full update rehearsal stays in step 7.

## A flaw this step fixes

Today two threads report to the window. The reader thread reports events and the end of a connection; the supervisor thread asks `status` first and reports the start afterwards. If the recorder goes away during that first `status`, the window hears "gone" and "connected" in either order. After "gone, connected" it believes it is connected, and it ignores the real "connected" that follows (`onDaemonUp` returns early). Its library then stays empty until the recorder goes away once more. Events can also overtake the status they belong after.

One thread will report everything, in the order it happened.

## Review focus

- Order: `Connected`, then events, then `Disconnected`. No `Connected` for a connection that is already gone.
- `Disconnected` ends every connection, also one that was never announced: the old window asks `daemon_connected` once at start and may have seen it.
- When `Disconnected` is told, `is_connected()` already answers false.
- The clips folder is opened to the webview before the webview hears of it.
- An install: refused while another runs, without touching the progress bar of the running one. The recorder cannot be started during it, whoever asks.
- After a successful install the flag stays set. This process is the old build then, and all it may do is exit.

## Task 1: The crate and the move

Files: `crates/trix-client/{Cargo.toml,src/lib.rs}` (new); moved from `crates/trix-ui`: `src/{pipe,pipe_reader,daemon}.rs`, `src/update/`, `tests/pipe_roundtrip.rs`; root `Cargo.toml`, `crates/trix-ui/Cargo.toml`, `Cargo.lock`.

- [x] Move the files unchanged. Dependencies and the reasons written beside them move along; `trix-ui` keeps `tauri`, `tauri-plugin-single-instance` and `serde_json`.
- [x] `lib.rs`: `pub mod daemon; mod pipe; pub mod pipe_reader; pub mod update;` (`pipe_reader` is public for the integration test only).
- [x] The integration test imports the library instead of including the file by path.
- [x] `Cargo.lock`: only the new member and the shorter list of `trix-ui`.

## Task 2: One voice for the recorder

Files: `crates/trix-client/src/daemon.rs`, `pipe.rs` (test helpers shared).

```rust
/// What a window is told about the recorder, in the order it happened.
pub enum Notice {
    /// Carries the recorder's `status`, or `Null` if it could not give one.
    Connected(Value),
    Disconnected,
    Event(Event),
}

impl Supervisor {
    pub fn start(notify: impl Fn(Notice) + Send + 'static) -> Arc<Self>;
    pub fn is_connected(&self) -> bool;
    pub fn call(&self, cmd: &str, args: Map<String, Value>) -> Result<Value, String>;
    pub fn launch(&self) -> Result<(), String>; // refuses during an install
    pub fn stop(&self) -> Result<(), String>;
    /// One connection, from its first `status` to its end. Returns how long it lasted.
    fn session(&self, reader: impl BufRead + Send + 'static, writer: impl Write + Send + 'static, notify: &dyn Fn(Notice)) -> Duration;
}
```

- [x] Port with today's two threads, so that the flaw is still there.
- [x] Failing tests, over in-memory halves like those in `pipe.rs`:
  - a recorder that goes away during the first `status` is reported as gone, never as connected;
  - an event that arrives before the `status` answer is told after `Connected`.
- [x] Also: a refused `status` still counts as connected (`Null`); `is_connected()` is true inside `Connected` and false inside `Disconnected`.
- [x] Fix: the reader thread only queues (`Some(event)`, `None` for the end). The supervisor thread sets `current`, asks `status`, tells `Connected`, forwards the queue, clears `current`, tells `Disconnected`. No more looking every 120 ms.
- [x] A connect that failed lasted no time, so `after_connection` covers both cases of the retry loop.

## Task 3: The updater without a window

Files: `crates/trix-client/src/update/mod.rs`, `update/check.rs` (comments), `daemon.rs` (`launch`).

```rust
pub fn check_for_update(report: &dyn Fn(UpdateState)) -> Result<Option<Release>, String>;
/// `Ok` means: installed and the restart is arranged, now exit.
pub fn install(supervisor: &Supervisor, release: &Release, report: &dyn Fn(UpdateState)) -> Result<(), String>;
pub fn install_in_progress() -> bool;
pub fn open_releases_page(url: &str) -> Result<(), String>;
pub fn current_version() -> &'static str;
pub fn clean_up_after_update();
```

- [x] Tests first: a second install returns its text and reports nothing; a release that is not ours ends in exactly one `Failed` and gives the flag back; a check that ends during an install reports nothing; `launch` refuses during an install.
- [x] `install` claims the flag itself, so every window has the rule without knowing about it.
- [x] `Supervisor::launch` refuses during an install (moved from `commands.rs::start_daemon`); the updater's own relaunch uses the unchecked `start_recorder()`.

## Task 4: The old window on top of it

Files: `crates/trix-ui/src/{main,commands}.rs`, `notices.rs` (new), `update.rs` (new).

- [x] `notices.rs`: opens the clips folder to the webview (from `status.clip_dir`, or `clip_dir_resolved` in `config_changed`), then emits `trix-connected`, `trix-disconnected` or `trix-event`. Which folder a notice names is a plain function with tests.
- [x] `update.rs`: the four commands, each on `spawn_blocking`; `app.exit(0)` after a successful install; a task that could not run is reported too.
- [x] `commands.rs`: the rule about installs is gone from `start_daemon`.

## Task 5: Gate and words

- [x] `scripts/ui-isolation.ps1`: no `trix-core` under `trix-ui` or `trix-client`, no `tauri` under `trix-client`. Show that it fails when the rule is broken.
- [x] Comments that name the moved files: `trix-cli/src/main.rs`, `trix-daemon/src/{dispatch,presence}.rs`, `state.svelte.ts`, `Settings.svelte`, `scripts/{ui-smoke,update-smoke}.ps1`. README: crate and gate tables.

## Task 6: Proof

- [x] Tests of the whole workspace and of the frontend; test names compared with the list from before the move.
- [x] clippy, fmt, release builds, `trix-client` compiled on its own (its Windows features must be complete without help from the other crates).
- [x] Gates: ui-isolation, ui-smoke, update-smoke, daemon-smoke, protocol-smoke.
- [x] The real old window, release build, scratch settings and clips, read through WebView2's debugging port: no recorder; "Start Trix"; connected with clips and pictures; an event from outside; the recorder gone and back; the clips folder changed while the window is open, pictures still there; "Check now"; an install that is refused.

## Results (2026-12-19)

Every task is done. Nothing is committed.

Old flaws found on the way, both also in 1.6.1:

- **The order flaw** described above: two tests failed on the port with today's two threads and pass with one.
- **The install lock.** A refused second install released the lock of the running one, so a third attempt or "Start Trix" would have been let through in the middle of an install. `InstallGuard::claim` ended in `.then_some(Self)`, which builds the guard even when the claim is refused; dropping it gave the flag back. The new test for a second install found it. It is a `match` now.

Found while re-reading the new code: events of a connection that was never announced were still passed on. They are dropped now, and a test checks it.

| Check | Result |
|---|---|
| Rust tests, whole workspace | 466 passed, 16 ignored (before: 457 and 16). 10 new; only the duplicate named above is gone |
| Frontend | 268 passed; its build is byte for byte the one from before |
| clippy, fmt, release builds | no warnings; `trix-client` also compiles on its own |
| `Cargo.lock` | gained `trix-client`, nothing else; no version changed |
| Gates | ui-isolation, ui-smoke, update-smoke, daemon-smoke, protocol-smoke pass |
| The real old window, release build | 29 of 29 checks |
| `trix-ui.exe` | 5,169,152 bytes (before: 5,140,992) |

In the real window: connected 2.9 s after "Start Trix", a killed recorder noticed after 0.4 s, "Check now" answered in 0.9 s.

`ui-isolation.ps1` fails for each of its three rules when that rule is broken, and for a crate it does not know. It used to fail for nothing when another cargo held the package lock, because it read cargo's own message as a result; that is fixed.

The recorder and the CLI changed in comments only since step 1, so the measurements of step 1 still stand.

Left for step 7: a full update with a real swap.
