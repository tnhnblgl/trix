# The empty app — implementation plan

Step 3 of `docs/superpowers/specs/2026-12-18-trix-native-app-design.md` §12. Executed inline, in this order. Nothing is committed until the user asks.

**Goal:** `Trix.exe` with both roles: a gpui window with title bar, tabs, status pill and problem bar, and the recorder behind `--background`. Usable beside the old UI. Clips, Shots and Settings are placeholders until steps 4–6.

**Architecture:** `trix-app` (thin program) links `trix-window` (gpui window, talks only over the pipe) and `trix-daemon` (recorder, now callable as a library). Every rule about the recorder lives in `trix-window::model` as plain Rust that takes inputs and returns orders, so it is tested without a window.

## Constraints

- `trix-window` depends on `trix-client` and `trix-proto`, never on `trix-core`, `trix-daemon` or Tauri. `scripts/ui-isolation.ps1` checks it.
- The old programs (`trix-daemon.exe`, `trix-ui.exe`, `trix.exe`) keep working and behaving as they do.
- No `unwrap`, `json!` or panicking index on a path a pipe message or a click reaches (`panic = "abort"`). Zero warnings, clippy included.
- UI text in English. Colours, sizes and texts from spec §4 and §6.
- Limits to prove (§10): idle and minimised ≤ 3 M cycles/s, start to content ≤ 0.5 s, window ≤ 100 MB, recorder role ≤ today + 2 MB.
- Logo and tray drawings wait for the user's choice (drafts: canvas page "Logo ve tepsi simgesi"). Until then today's logo and drawings stay.

## Decisions made while planning

1. **Name.** `Trix.exe` and the CLI's `trix.exe` are the same file name on Windows, and both would land in `target\release`. The cargo binary is `trix-app`; `scripts/build-app.ps1` builds it and copies it to `target\app\Trix.exe`. Step 7 renames the CLI.
2. **"Starting…"** The spec shows Not recording while there is no connection. Taken literally the pill would flash orange for a second or two at every start. So for the first 5 seconds without a recording, the same grace the recorder uses, the pill says "Starting…" in grey.
3. **Whose recorder is it?** The window asks Windows which program serves the pipe, and compares path and version. No protocol change, and it works with 1.x recorders, which cannot tell.
4. **One recorder.** The pipe name is claimed first thing, before the tray icon and the hotkeys exist. Today a second recorder shows a second tray icon for a moment and leaves it behind.
5. **Focus without fake keys.** gpui's `activate_window` presses a made-up Alt key to get past Windows' foreground rules. Trix starts again from a click, so the second program may hand its right over (`AllowSetForegroundWindow`), and no key press is needed.
6. **Notices** for gpui's dependencies move to step 7, with the zips they ship in.

## Files

| | |
|---|---|
| `vendor/gpui_platform_windows/` | our copy, moved from `spike/native-ui/patches/` |
| `crates/trix-proto/src/state.rs` | + `Reason::sentence`, shared by tray and window |
| `crates/trix-daemon/src/run.rs` | new: `init_logging()`, `run(Programs)`, from `main.rs` |
| `crates/trix-daemon/src/programs.rs` | new: `Programs::{separate, single}`: what "Open Trix" starts, what autostart writes |
| `crates/trix-daemon/src/{pipe,window,tray,autostart,state}.rs` | `Listener::bind` / `serve`; menu order; `Programs` instead of fixed names |
| `crates/trix-client/src/{daemon,peer}.rs` | `RecorderProgram`, `Peer { pid, exe }`, `ensure`, exact `pipe_exists` |
| `crates/trix-pipe/` | new, for `trix-client/src/pipe_reader.rs` and the loop in `trix-daemon/src/pipe.rs`: neither end looks every 25 ms any more whether something arrived |
| `crates/trix-window/src/model/{recorder,diagnostics}.rs` | new: the rules |
| `crates/trix-window/src/{instance,opening,windows_version}.rs` | new: one window, when and where it is shown, Windows build |
| `crates/trix-window/src/views/{theme,icons,controls,title_bar,problem_bar,stopped,placeholder,shell}.rs` | new: the screens |
| `crates/trix-app/{src/main.rs,build.rs}` | new: roles, icon, version info |
| `crates/trix-app/examples/scaled.rs` | new: the real window at another display scale |
| `crates/trix-core/src/encode/{h264,mf}.rs` | not planned: the crash at the end of a recording (results below); encoder names read in one place |
| `scripts/{build-app,app-smoke,measure-window}.ps1`, `scripts/ui-isolation.ps1` | build, real-window checks, §10 |

## Task 1 — gpui copy

- [x] Move the copy to `vendor/`, `[patch.crates-io]` and `exclude` in the root manifest, path in the spike's manifest. "Trix spike patch" becomes "Trix patch".
- [x] Fix 1 (upstream `registry.rs`): a failed `RedrawWindow` in the vsync loop keeps its request.
- [x] Fix 2 (upstream in gpui core): a frame request that gpui skips because a draw is on the stack asks for another frame. **Dropped, it is not needed here:** after every update gpui asks for a frame for each window that still needs one (`flush_effects`), so a skipped one is made up for.
- [x] `frame_probe` gets `PROBE_MODE=reenter`: one more frame is needed while the first is drawn, and nothing else asks for it. It finishes without fix 2 (the frame came after 202 ms), which is what settled the point above. `static`, `tick`, `animate` as before; `animate` draws 165 times a second with no gap over 8.1 ms.

## Task 2 — recorder as a library

- [x] `Reason::sentence` in `trix-proto`; `tray.rs` uses it.
- [x] `Programs`, with tests for both layouts, odd paths included. `autostart` and `open_app` take it from the `Daemon`.
- [x] `pipe::Listener::bind(name)?.serve(handler)`; `serve_at` stays for tests. Test: a second bind of the same name fails while the first is held, before anyone connects.
- [x] `run.rs`; `main.rs` is three lines. Order: logging, config, shutdown handler and watcher, **claim the pipe**, then as before.
- [x] `quitting`: the watcher broadcasts it first and exits no sooner than 100 ms later, so that each client's thread can write it. The console path's arithmetic (`SHUTDOWN_DISARM_BUDGET`) is unchanged, because the 100 ms run beside the disarm.
- [x] Menu: **Open Trix** (bold, the default), Pause / Resume / Try again, Open clips folder, Change clips folder…, line, Quit. `open_app` hands its foreground right to the window it starts.

## Task 3 — client

- [x] `Peer`: pid from `GetNamedPipeServerProcessId`, path from `QueryFullProcessImageNameW`, both canonical. `Notice::Connected { status, peer }`.
- [x] `RecorderProgram { program, args }`; `Supervisor::start` keeps `trix-daemon.exe`, `Supervisor::start_with` takes another one.
- [x] `Supervisor::ensure() -> Result<(), String>`: starts the program if nobody holds the pipe, and returns once the pipe is there, or says why not (it ended, with its exit code; it did not answer in 10 s). It also cuts the supervisor's pause short, so the window does not sit it out.
- [x] `pipe_exists`: only "no such file" means no. "All instances busy" was read as gone.

## Task 4 — rules

`model::recorder::Recorder::handle(Input, Instant) -> Option<Order>`

- [x] Opening: nobody there → `Ensure`; connected, ours, `idle` → `Arm`; `paused` stays.
- [x] Not ours → `Replace` (shutdown, wait, start). At most twice in a row, then the stopped screen. A recorder that will not go → stopped screen asking to quit it from its tray icon.
- [x] Gone without `quitting` → `Ensure`; again within 60 s → stopped screen. `quitting` → `Close`.
- [x] Pill: click toggles; one request at a time; the answer to `arm` sets the state, so nothing flickers, but only until the recorder has spoken itself: `state_changed` reaches the window by another way, often first, and knows the reason.
- [x] Grace 5 s for "Starting…", 15 s without any connection → stopped screen. `next_look()` says when to look again; no timer runs otherwise.
- [x] Fix button per reason (§4). Diagnostic info from a fixed list of settings, so nothing private can slip in later; a message that holds a path is left out.

## Task 5 — window

- [x] Title bar, pill, tabs, problem bar, stopped screen, placeholders. Every control: role, label, reachable with Tab, focus ring only for the keyboard (`focus_visible`), Enter and Space.
- [x] Segoe UI Variable on Windows 11, Segoe UI on Windows 10.
- [x] No pipe call on the window's thread. One request at a time, which the model sees to, on gpui's background threads; every result comes back through `Shell::on`.
- [x] One window per session: a named event; the second start signals and leaves.
- [x] Shown once it is drawn and a screen reader can ask what is in it (`opening.rs`); gpui does it the other way round.
- [x] Choose folder: a dialog of the window, not the recorder's `folder.pick`, which opens behind it.

## Task 6 — program

- [x] Roles, `--version` (console and pipe), logging like the recorder's (the window only with `-v`), AppUserModelID for the window only.
- [x] Icon and version info ("Trix"). Check that gpui's manifest (per-monitor DPI, common controls 6, segment heap) is in the exe once, and what it changes for the recorder role: `monitors.list`, tray menu, folder dialog.

## Task 7 — proof

- [x] `ui-isolation.ps1` with `trix-window`; whole workspace: tests, clippy, build without warnings; the old gates (`ui-smoke`, `protocol-smoke`, `recorder-states-smoke`) with `trix-daemon.exe`, and the recorder ones with `Trix.exe --background`.
- [x] `app-smoke.ps1` with the real window over UI Automation: opens, Ready, pause and resume with the pill, second start focuses, killed recorder comes back, killed twice gives the stopped screen and Start works, a 1.6.1 recorder is replaced, `shutdown` closes the window, missing clips folder shows the bar.
- [x] Screenshots at 100 %, 125 % and 150 %, compared with the boards.
- [x] `measure-window.ps1` and `recorder-cost.ps1` against §10. If the recorder role is too big: delay-load. **Not needed:** it is 0.5 MB bigger.

## Task 8 — logo and tray icon (after the user's choice)

- [x] Exe icon, title bar, README picture, `assets/`. The Discord picture is uploaded by the user on the day 2.0 ships.
- [x] Tray drawings as shapes drawn at the real icon size, for light and dark taskbars, changing when the theme changes.

## Task 9 — papers

- [x] README crate table, spec (decisions 1–6 where they differ), this plan's results, memory.
- [x] Report to the user in Turkish, with a short hand test.

## Results (2026-12-19)

The user tried it the same day: "Denedim çalışıyor". They chose logo and tray icon **A · Dilim** (Task 8), want no 1.6.2 for the crash below, raised the idle limits from 3 to 4 M cycles/s, and put off the repeated Intel measurement (`recorder-cost.ps1 -Gpu power-saving` with the changed warm-up) until later. Nothing is committed.

### Found on the way

- **A crash when a recording stops, on NVIDIA cards, in 1.6.1 too.** `recorder-states-smoke` lost the recorder once: access violation in `ntdll`. The dump showed a thread of `nvEncMFTH264x.dll` entering a lock that had been deleted. NVIDIA's encoder finishes a picture on a Media Foundation work queue without keeping itself alive, so whoever lets go of it with a picture inside pulls it away under that thread. What was tried, with 900 encoders each:

  | End of the encoder | NVIDIA |
  |---|---|
  | as before: `ShutdownObject`, release | crashed in every run, mostly within the first 25 |
  | after end of stream, drain (until `METransformDrainComplete`), flush, end of streaming, or without the D3D manager | crashed in every run |
  | released 20 ms after `ShutdownObject` | no crash, but some took 5 s |
  | **after every picture has come out** | no crash in 3,000, 3 ms; also none on one busy core |

  Intel's encoder never crashed, and loses no time with the new way. The real recorder on a still screen, stopped within 250 ms of starting: 1.6.1 crashed 2 times in 250 and once took 5 s; the build before the fix 2 in 190; after it 0 in 300, stopping as fast as before (142 ms). With 60 pictures a second going through the encoder, as in a game, the old way crashed 19 times in 608 stops and the new one 0 times in 600. The test `an_encoder_can_be_let_go_at_any_moment` (`--ignored`) goes through every GPU of the computer and fails without the wait.
- **Both ends of the pipe polled** every 25 ms: 7.9 M cycles/s in the window and 7.1 M in the recorder per open window. `trix-pipe` replaced it; both are 0 now.
- "Choose folder" opened its dialog behind the window, and a screen reader that asked too early was told the window is empty. Both fixed (Task 5).
- Intel's driver registers its encoder names as `IntelÂ®`. They are repaired where they are read.
- `recorder-cost.ps1 -Gpu` measured a file it had just copied, and the first start of such a file brings 4–10 MB of it into memory. It starts and records once before it measures now; that change still has to be run (it shows a small window, and the user put it off).

### Checks

| Check | Result |
|---|---|
| Rust tests, whole workspace | 525 passed, 17 ignored (before: 466 and 16) |
| clippy, fmt, release builds | no warnings |
| Gates | ui-isolation (6 rules), ui-smoke, update-smoke, daemon-smoke; protocol-smoke and recorder-states-smoke with `trix-daemon.exe` and with `Trix.exe --background`, the latter two rounds each |
| `app-smoke.ps1`, the real window | 43 checks, a 1.6.1 recorder being replaced among them |
| Pictures at 100, 125 and 150 %, and at the smallest size | as on the boards |
| "Copy diagnostic info" with a real recorder's answers | every field filled, no folder, no name |

### Against §10

| | Limit | Measured |
|---|---|---|
| Start to content | 500 ms | 200–202 ms |
| Window memory | 100 MB | 57 MB, private 80 MB |
| Window idle, visible | 4 M cycles/s (3 at first) | 2.8–3.4 M |
| Window minimised | 4 M cycles/s (3 at first) | 2.0–3.3 M |
| Recorder in `Trix.exe`, recording, NVIDIA | 1.6.1 + 2 MB | 88.1 MB (1.6.1: 87.5) |
| The same on Intel | 1.6.1 + 2 MB | 0.5 MB more than `trix-daemon.exe` (165.3 and 164.8), which needs what 1.6.1 does (176.4 and 176.2–176.5) |
| Lost frames, window open | none more | 0 of 1,720 |
| Recorder, not recording | | 1.9 M cycles/s (1.6.1: 8.7–10.1), 14.8 MB (12.5–13.4) |

**The idle window was at its first limit of 3 M, sometimes just over, so the limit is 4 M now.** 1.8–2.5 M of it is a thread that NVIDIA's driver starts in every program with a Direct3D device and wakes 60 times a second; Trix itself needs 0.5–0.6 M, for gpui's look at covered windows four times a second. Compare today's UI: 7.7 M. Asking Direct3D for no helper threads leaves that one alone.

1.6.1 and the new recorder cost the same CPU time while recording, measured on the same evening (Intel 222 and 223 M, NVIDIA 92 and 91 M). The higher numbers of step 1 came from the conditions, not from the programs.
