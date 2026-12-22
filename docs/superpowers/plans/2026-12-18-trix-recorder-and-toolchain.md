# Recorder and Toolchain Implementation Plan (2.0, step 1)

> **For agentic workers:** Use superpowers:executing-plans for inline implementation.

**Goal:** Build everything on Rust 1.100.1, and make the recorder know, say and repair it when it is not really recording.
**Architecture:** The engine reports an interruption while it has no live session. A small state machine in the daemon (`Recorder`) turns that, failed starts and pauses into the four states of the spec, and a thread that looks once a second retries and publishes changes to clients and tray.
**Tech Stack:** Rust 1.100.1, windows-rs 0.62, windows-capture 2.0, PowerShell 5.1 for the gates.
**Spec:** docs/superpowers/specs/2026-12-18-trix-native-app-design.md §4, §10, §12 step 1

## Global constraints

- Local branch `feat/native-app`. Commit or push only when the user asks. Nothing ships before 2.0.
- No new dependencies; `Cargo.lock` unchanged (`--locked` everywhere). `trix-ui` must not depend on `trix-core`.
- Zero warnings: `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- Release builds abort on panic: no `unwrap`, `json!` or failing index on a path reached by a socket message, the tray or a hotkey.
- The tray's pump thread never waits for the daemon's lock.
- Unit tests never take the recording slot, never touch the real `%APPDATA%\trix`, never scan the real clips folder.
- Today's wording of `arm`, `clip` and `screenshot` errors stays. Keys are added to the protocol, never renamed or dropped.
- rustfmt is not part of the 1.100.1 toolchain here; format with `cargo +1.97 fmt`.

Not in this step: the `quitting` event and the new menu order (step 3), re-arming after a settings change (step 6, the window does it), switching `auto_arm` on together with "Start with Windows" (step 6).

## Baseline: 1.6.1 on 2026-12-18

`scripts/recorder-cost.ps1`, 60 s per phase, 1920x1200, 60 fps, 14 Mbps, 15 s buffer. Working set / CPU / lost frames.

| | NVIDIA | Intel |
|---|---|---|
| Not recording | 13.4 MB / 7.5 M cycles/s | 14.4 MB / 7 M cycles/s |
| Recording, window closed | 88.8 MB / 119 M / 0 of 3,443 | 174.7 MB / 237 M / 0 of 3,307 |
| Recording, window open | 96.1 MB / 113 M / 0 of 3,478 | 179.2 MB / 232 M / 0 of 3,128 |

Tests on unchanged code, rustc 1.97.0: 425 passed, 16 ignored.

## Review focus

- A dead engine must never read as armed. Reproduce the bug with a failing test before fixing it.
- Locks: `published` → `recorder` → `config`. `clients` alone or under `published`. Nobody asks for `published` while holding `recorder`.
- The clips folder is checked outside the `recorder` lock: a dead network drive answers after half a minute.
- A pause ends retries, also when it lands between the two halves of one attempt.
- Quitting must not look like a lost recording.
- One notification per loss, none while a window is connected.
- An engine that starts and dies every few seconds counts as not recording.

## Task 1: Toolchain

Files: `rust-toolchain.toml` (new), `.github/workflows/release.yml`, the 8 `chunks_exact` spots in `trix-core` audio and `trix-daemon/src/autostart.rs`.

- [x] Run the unchanged tests on 1.100.1; same result as on 1.97.0.
- [x] Pin `channel = "1.100.1"`, `profile = "minimal"`, `components = ["clippy"]`.
- [x] Replace `chunks_exact(N)` with `as_chunks::<N>()` where clippy asks for it.
- [x] CI: install the pinned toolchain right after checkout. Proven only by the next CI run.
- [x] Clippy without a warning.

## Task 2: Names for states and reasons

Files: `crates/trix-proto/src/state.rs` (new), `lib.rs`.

- `RecorderState { Idle, Ready, Paused, NotRecording }`, `Reason { ClipDir, Monitor, Encoder, Busy, Capture }`, both with `as_str()`; `Problem { reason, message }`; `StateReport { state, problem }` with `of(state)` and `to_fields() -> Map<String, Value>`.
- [x] Test: the handwritten fields are what serde reads, for every state and reason; the wire names are fixed.

## Task 3: Failures that say what they are

Files: `crates/trix-core/src/blocked.rs` (new), `control.rs`, `encode/h264.rs`, `capture/wgc.rs`, `capture/duplication.rs`.

- `enum Blocked { Monitor { index, detail }, Encoder, Busy }` inside `anyhow::Error`; `blocked::problem(&anyhow::Error) -> Problem`, anything else is `Reason::Capture`.
- `wgc::start` keeps our own error when the handler could not be built, instead of formatting it away.
- [x] Tests: the reason survives added context; a missing monitor is named as one by both capture methods.

## Task 4: The engine reports interruptions

Files: `crates/trix-core/src/engine.rs`, `replay.rs`.

- `EngineStatus.interruption: Option<Interruption { since, problem }>`. The first moment is kept, the newest reason wins, the buffer reads empty.
- `EngineHandle::start_with(status, body)` (what `spawn` is built on, and what the daemon's tests use) and `is_finished()`.
- `rebuild_loop(commands, status, settle, print, session)` apart from what a session is. Unchanged: 2 s wait, 30 failures, a session of 10 s resets the count.
- A live session clears the interruption, except after three short-lived ones in a row: then it has to last 10 s.
- [x] Tests: first moment and newest reason over 30 failures; a first failure is not retried; `Stop` ends the wait; the three-short-sessions rule; an engine that ended by itself says so.

## Task 5: The daemon notices and repairs

Files: `crates/trix-daemon/src/recorder.rs` (new), `watch.rs` (new), `state.rs`, `clients.rs`, `main.rs`, `lib.rs`.

- `Session { engine, slot, input }`; `open_session(config, gains)` takes the slot first, then starts the engine.
- `Recorder` phases Idle, Paused, Running, Failed. Reported as not recording after 5 s without a live session. Retry after 10 s, doubling to 60 s. `encoder` is not retried while no recording has worked since Trix started. An engine that ends without an error was told to stop.
- `Daemon::watch()` every second: take `settings_changed`, notice an ended engine, retry when due, publish.
- `publish_state()` sends only differences: `state_changed` always, `armed`/`disarmed` when entering or leaving Ready, and asks for a notification once per loss when nobody is connected.
- `status` gains `state` and `problem`; `armed` is true only while Ready; `stats` only while Ready.
- [x] Reproduce on today's code: an engine whose thread has ended still reads `armed: true`.
- [x] Tests with fake engines: the dead engine; a short gap stays hidden, a long one shows; a failed start explains itself and is retried; a pause ends retries; a settings change retries at once; an unusable folder is `clip_dir`; one loss is told once; the 10/20/40/60/60 sequence; the encoder rule; the status key list; the watch thread on its own.

## Task 6: The tray shows it

Files: `crates/trix-daemon/src/window.rs`, `tray.rs`.

- Icon: ring (idle, paused), disc (ready), orange `#FF8A3D` disc with "!" (not recording). Tooltip names the state and the reason.
- Menu item: Pause, Resume, Start recording, Try again. Its action comes from the same read as its label. "Try again" may notify again.
- Notification "Trix is not recording" with one sentence per reason; a click opens Trix.
- Found on the way: the hidden window was message-only, and Windows sends broadcasts to top-level windows only. `TaskbarCreated` never arrived, so the icon was gone for good after an Explorer restart, and never appeared when Trix was up before the taskbar at login. It is a hidden top-level window now, and answers `WM_CLOSE` (installer, `taskkill`) by quitting in order.
- [x] Tests: three distinct drawings, every text fits its Windows buffer, label and action per state. Look at the drawings at 32 and 16 px.

## Task 7: Protocol text and gates

Files: `docs/superpowers/specs/2026-07-26-trix-desktop-ui-design.md` §4, `scripts/recorder-states-smoke.ps1` (new).

- [x] Document `state`, `problem`, `state_changed`, and that a failed `arm` is retried.
- [x] New gate against the release build, in a scratch `%APPDATA%`: busy while `trix replay` runs, then ready by itself; missing monitor, then ready at once after `config.set`; unusable folder, then ready by itself; a pause stays a pause. 18 checks.
- [x] Release builds; gates `daemon-smoke`, `protocol-smoke`, `arm-cycle-leak`, `ui-isolation` and the new one. All pass. `protocol-smoke` had a fault of its own: its last step started `trix replay` with the hotkey the daemon was holding; the step now has a config with another one.

## Task 8: Proof with real recordings

- [x] Clips parsed as MP4: WGC on NVIDIA, WGC on Intel, Desktop Duplication; PC sound and microphone on each. Every sample in place, decoded with Windows' own decoder, 58–59 fps from a 60 Hz source, sound within 20 ms of the picture's length. A quiet 440 Hz test tone comes back at -52.6 dB, the same as in a 1.6.1 recording. The microphone is open on each; what it sounds like is the user's hand test.
- [x] A screenshot on each. 1920x1200, the right picture.
- [x] `scripts/recorder-cost.ps1` against 1.6.1, alternating, on both cards: memory ≤ today + 2 MB, no more lost frames. 30 s per phase, window closed:

  | | new | 1.6.1 |
  |---|---|---|
  | NVIDIA, memory | 88.6, 89.8, 88.7 MB | 89.1, 88.3 MB |
  | NVIDIA, CPU | 138–142 M cycles/s | 152–157 M cycles/s |
  | NVIDIA, lost frames | 1 of 5,259 | 0 of 3,540 |
  | Intel, memory | 173.5 MB | 174 MB |
  | Intel, CPU | 295 M cycles/s | 297 M cycles/s |
  | Intel, lost frames | 0 of 1,704 | 0 of 1,701 |
  | Not recording | 13.8 MB (Intel 12.9) | 13.3 MB (Intel 12.4) |

  The one lost frame was in the first of three NVIDIA runs and did not come back. With 1.6.1's window open on the new recorder: 96.8 MB, 0 of 1,752 lost.
- [x] The old window with the new recorder: ready, lost, ready again. Also paused.
- [x] Not planned, run as well: the ten hardware tests the normal round skips (`--ignored` in `trix-core` and `trix-daemon`): microphone, encoder, sound decoding, and trimming and export with a clip from each capture method (`TRIX_TEST_CLIP`). All pass.
- [x] By hand, by the user (2026-12-18, "it all works"): change the resolution while recording; restart the graphics driver (Win+Ctrl+Shift+B); unplug an external monitor if there is one; listen to a clip with the microphone; the tray menu and the notification.
