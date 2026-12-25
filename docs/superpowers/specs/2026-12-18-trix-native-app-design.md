# Trix 2.0: one native app — design

**Status: approved by the user, 2026-12-18. The steps in §12, the per-game settings (§14) and sharing to Discord (§15) are built; the release (§13) is left.** Each step has its own implementation plan in `docs/superpowers/plans/`.

Mockups (private canvas): https://claude.ai/artifact/XSv5S25YW4qPGKhVHQTrjS — boards `Main`, `ClipPage` and `Settings` are direction A, "Studio", which the user chose. `Telemetry` and `System` were not chosen.

## 1. Goal

Replace the Tauri + Svelte + WebView2 window with a native one drawn by gpui, in the Studio design, and turn Trix's three programs into one `Trix.exe`. Keep the motto: "for people whose PC cannot spare the frames".

Why: the user finds today's UI amateurish and wants maximum performance. Measured on this machine, library screen, 202 clips (Phase 0 spike, 2026-12-15..17; cycles = million CPU cycles per second):

| | Today (Tauri) | gpui spike |
|---|---|---|
| Memory | 372–388 MB | 68 MB |
| Processes | 7 | 1 |
| Time to content | 0.5–0.8 s | 0.23–0.28 s |
| Idle, window visible | 7.7 | 2.0–2.3 |
| Idle, minimised | 4.9 | 1.8–2.5 |

## 2. Decisions

**The user's decisions** (2026-12-17 and 18):

1. The new UI ships only when it does everything the old one does. One switch, in **2.0**; then the Tauri UI is deleted. **Nothing ships before 2.0**: no 1.x release in between, not even for the recorder fix in §4 or the new toolchain.
2. The RAM estimate under the replay-buffer setting ships in 2.0. The filmstrip in the trim bar waits until after 2.0.
3. **One build workspace on Rust 1.100.1** for everything, chosen over a separate workspace for the UI.
4. Trix is **ready as soon as it opens**. The buffer seconds and fill bar leave the UI.
5. Trix becomes **one app**.
6. Two more features ship in 2.0, each with its own spec, built after this one: per-game settings (§14) and upload services (§15). 2.0 is released when all three are done.
7. Discord is the first upload service.
8. Asked for on 2026-12-18, to come with 2.0: a **new logo**, a **new clip sound**, and a **tray icon that means something** instead of the circle. For the clip sound the user hears several alternatives and picks one. (Chosen: logo and tray icon "Dilim" on 2026-12-19; on 2026-12-21 the sound "İki nota", two struck wooden notes, and its second note alone for a screenshot.) The tray icon has to work at 16 px, on a light taskbar too (today's white one nearly disappears there), and still tell recording, not recording and "something is wrong" apart (§4).

**My calls, stated to the user without objection:**

- No sort menu in 2.0 (the mockup shows one; today's UI has none). The library stays newest first.
- The latest clip, shown large at the top, is not repeated in the grid below.
- Clip actions move from under the video into the right-hand details panel.
- Shots are grouped by day like clips, without the large top area (no mockup was drawn for Shots).
- UI language stays English, theme stays dark only.

**Confirmed by the user, 2026-12-18.** These came out of reading today's code while finishing the spec:

- The recorder notices when capture has died, says so, and keeps trying until it works (§4).
- When recording stops or cannot start while no window is open, a Windows notification says so (§4).
- Settings that need a new recording session apply by themselves a second after the last change. The "Re-arm now" notice goes away (§4).
- "Stats interval" leaves the Settings screen (§6). Only the buffer meter used it, and the meter is gone.
- On the clip page the delete question appears in the details panel, because nothing can be drawn over the video (§7).
- In fullscreen the controls hide after two seconds (§7). Today they always stay.

## 3. Programs and roles

One file, `Trix.exe`, two roles in separate processes:

- **Window role** (default): the gpui window. Exits when its window closes, so its memory is fully returned. Task Manager shows two "Trix" entries while the window is open; the user was told.
- **Recorder role** (`Trix.exe --background`): today's daemon — capture, replay ring, hotkeys, tray icon, control pipe, Discord presence. Stays in the tray after the window closes. Started by the window role when no recorder is running, and by "Start with Windows".

Rules:

- A window crash must not lose the buffer. That is why the roles are separate processes.
- The window talks to the recorder only over the pipe with `trix-proto`, exactly like any third-party client. `scripts/ui-isolation.ps1` keeps enforcing it (§5).
- One window: starting Trix again focuses the open window. One recorder per user, guaranteed as today by the pipe's first-instance flag.
- If the recorder crashes, the window starts it again by itself. If it crashes again soon after, the window shows the "recorder stopped" screen with the reason and a Start button.
- If a recorder from another folder or another version owns the pipe, the window asks it to `shutdown` and starts its own.
- Tray menu: Open Trix, Pause/Resume, Open clips folder, Change clips folder…, Quit. Quit ends the recorder and closes the window: the recorder sends a `quitting` event first, and the window closes on it. A pipe that breaks without that event is a crash.
- `trix-cli` (`trix.exe` today: probe, record, replay) goes, from the download and since 2026-12-22 from the repo too. Its place in bug reports is taken by **Settings → Trix → "Copy diagnostic info"**: version, Windows build, monitors, encoders, settings and current state, gathered over the pipe with existing commands — without folder paths, user name or webhook addresses.
- The window sets an explicit AppUserModelID, so taskbar pins stay with `Trix.exe`. *(Wrong, and gone since 2026-12-25: a pin made of the file, or of the window of 1.x, has its path as identity, so Trix got a second button beside it. The window now takes the identity of the pin there is: `crates/trix-window/src/taskbar.rs`.)*
- The version resource of `Trix.exe` carries `FileDescription` "Trix". Windows puts that name above every notification of the tray icon, and the file name when it is missing: seen in step 1 as "trix-daemon.exe".
- The libraries of Windows that only the window needs are loaded when it first calls them (`trix-app/build.rs`). The recorder is the same program and would hold them all in memory for nothing: 2 MB.

## 4. Ready on open

Starting Trix starts recording. There is no Arm button; the title-bar pill replaces it. Because nobody presses a button and watches the result any more, the recorder itself must always know, and say, whether it is really recording.

**States**, held by the recorder so they are right with the window closed:

| State | Meaning | Pill |
|---|---|---|
| `idle` | Started with Windows with `auto_arm` off; nobody has asked for recording yet | never seen: the window arms when it opens |
| `ready` | Recording into the buffer | **Ready**, cyan `#0AE7FB` |
| `paused` | The user paused, with the pill, the tray or a client's `disarm` | **Paused**, grey |
| `not_recording` | It should be recording and is not | **Not recording**, orange `#FF8A3D`, with the reason and a fix button |

Cyan keeps its meaning: Trix is recording. Clicking the pill toggles Ready and Paused. The tray icon and its tooltip show the same state. While the window has no connection to the recorder, the pill shows Not recording. One exception: for the first 5 seconds after opening, or after asking for a recording, it says "Starting…" in grey, or every start would flash orange.

**Rules:**

- Opening the window arms the recorder when it is `idle` and leaves `paused` alone. A pause lasts until the user resumes or the recorder starts anew; closing and reopening the window does not resume it.
- When capture is lost, the engine's own quick retries (every two seconds) stay. After five seconds without a live session the state becomes `not_recording`. Shorter gaps, such as a game changing the resolution, do not show.
- When the engine gives up, or cannot start at all, the recorder starts it again after 10 seconds, doubling to at most 60, until it works or the user pauses. It does not retry `encoder` when no recording has worked since Trix started, because waiting does not add hardware. If recording did work before, it does retry: a graphics driver update takes the encoder away for a moment.
- In `not_recording`, the fix button and every accepted settings change make the recorder try again at once.
- When recording stops or cannot start while no window is open, the tray icon shows one Windows notification with the reason; clicking it opens Trix. One per loss, not per retry.

**Why the recorder had to change.** In 1.6.1 the engine retries 30 times in a row after losing the display (at least a minute), then its thread ends. Nothing in `trix-daemon` noticed: `status` and the tray icon kept saying armed, and the clip hotkey failed with "engine thread is gone". Reproduced with a test and fixed in step 1: the engine reports whether a session is live (`engine.rs`, `replay.rs`), and the daemon publishes the loss and repairs it (`recorder.rs`, `watch.rs`).

**Stopping a recording could crash the recorder** on NVIDIA cards, in 1.6.1 too; found and fixed in step 3. If recording stopped while a picture was still inside NVIDIA's encoder, the encoder was taken away under the driver's own thread: an access violation, about once in a hundred quick stops, or a stop that took five seconds. It matters more in 2.0, where a changed setting restarts the recording by itself. `H264Encoder` now waits until every picture has come out (a few milliseconds, at most half a second) before it goes (`encode/h264.rs`, with a hardware test that goes through every GPU of the computer).

**Reasons and fix buttons:**

| `reason` | Example | Button |
|---|---|---|
| `clip_dir` | The clips folder is missing or read-only | Choose folder |
| `monitor` | The chosen monitor is not connected | Choose monitor |
| `encoder` | No hardware encoder on this graphics card | Copy diagnostic info |
| `busy` | Another recording holds the recorder | Try again |
| `capture` | Anything else | Try again |

**Protocol additions.** Adding keys is safe for existing clients; renaming or dropping them is not.

- `status` gains `state` and `problem` (`{reason, message}` or null). `armed` keeps its meaning and becomes false when capture is lost.
- New event `state_changed` with the same two fields, sent on every change. `armed` and `disarmed` are still sent for older clients.
- New event `quitting`, sent before the recorder exits on request.
- `status` gains `config_file_exists`, so the window knows about the first run before it asks for a recording.
- `config.set` takes `restart: true`, and the new event `restarted` follows when a recording was started anew for it.
- What can keep the recorder busy for long (`arm`, `disarm`, `clip`, `screenshot`, `library.export`) is answered beside the client's other requests, so its events may come before its answer. `status` never waits for a busy recorder and then says what was told last. Added on 2026-12-22: a window has the recording start as soon as it opens, and got nothing else until that was done. The tray icon has two queues for the same reason, so a click opens the window while a clip is being saved.

**Settings that need a new session** (`config.set` returns them in `requires_rearm`): one second after the last change the recorder starts its recording anew, and the window shows "Applied. Recording restarted, so the last seconds were cleared." The recorder does it and not the window (changed 2026-12-21): a window that is closed right after a change would leave it undone, the pill would flash Paused, and per-game settings (§14) will need the same thing without a window. The recorder compares the settings its recording was opened with to those in force; one that is put back within the second clears nothing.

**First run and Windows start:**

- First run: the wizard (monitor, hotkey with live test, clips folder) stays. The recorder stays `idle` until the wizard finishes, then becomes ready.
- "Start with Windows" stays off by default. Switching it on in 2.0 also switches on `auto_arm`, shown directly under it as "Be ready right after Windows starts". Users coming from 1.x keep their values.
- UI wording is Ready/Paused; the protocol keeps `arm`/`disarm`. Reword the help texts that say "armed" (`capture_method`, `screenshot_hotkey`, `mic_device`, `auto_arm`).

## 5. Code structure

Single Cargo workspace on Rust 1.100.1, pinned with a root `rust-toolchain.toml`, also used by CI. Today CI takes whatever stable Rust GitHub's image has; the shipped recorder of 2026-11-14 was built with 1.99.1.

- `trix-proto` — additive changes only (§4).
- **`trix-pipe` (new library)** — the pipe itself, for both ends: overlapped reads and writes. Both ends used to look every 25 ms whether something had arrived, because a plain pipe handle allows only one operation at a time. That cost 7.9 M cycles/s in the window and 7.1 M in the recorder for each open window, minimised or not (§10).
- `trix-core`, `trix-daemon` — the recorder. `trix-daemon/src/main.rs` (319 lines: logging, Ctrl+C, shutdown watcher, auto-arm, start order) moves into the library as `run()`, for `trix-daemon.exe` and the recorder role alike. The program of its own went on 2026-12-23: only the gates still used it, and they now try out what people get, `Trix.exe --background`.
- **`trix-client` (new library)** — today's `trix-ui` Rust half without Tauri: `pipe.rs`, `daemon.rs` (supervisor), `update/`. A window gives it two callbacks and gets told: `Notice` (connected, an event, gone) about the recorder, `UpdateState` about an update. All notices come from one thread, in the order things happened. The old UI used this crate too for as long as it was here, so both behaved the same.
- **`trix-window` (new library)** — the window. Depends on `trix-client` and `trix-proto`, never on `trix-core` or `trix-daemon`; `scripts/ui-isolation.ps1` checks this crate and `trix-client`.
  - `model`: state and rules in plain Rust, no gpui. Ported from `web/src/lib/*.ts` and `state.svelte.ts` (932 lines) with their tests: trim range and snapping, grid navigation, settings fields and validation, hotkeys, volume, audio input, capabilities, clips, shots, day grouping (new), RAM estimate (new), size and time text, and which key does what on which screen.
  - `views`: gpui screens and controls. The page of a clip has two halves: `views/clips` owns the library and draws the list, the head row and the details panel; `views/stage` owns the video with its controls, also in fullscreen. Own small set of controls (button, icon button, toggle, stepper, select, slider, menu, dialog, keycap input, text field). No `gpui-component`. The text field starts from gpui 0.3's `examples/input.rs` (IME, selection, clipboard).
  - `video`: Media Foundation playback (§7).
- **`trix-app` (new program, `Trix.exe`)** — thin: chooses the role, answers `--version` and `restart-ui`, migrates from 1.x (§9). The only crate that links both halves. Windows sees no difference between `Trix.exe` and `trix.exe`, so the command-line tool was called `trix-cli.exe` from step 7 until it went on 2026-12-22. Which part of Trix a start is, is decided by `role.rs`; what 1.x leaves behind goes in `leftovers.rs`.
- gpui 0.3 from crates.io, with `[patch.crates-io] gpui_platform_windows` in the root `Cargo.toml` pointing at our patched copy in `vendor/`. Our changes were merged upstream on 2026-12-18 (zed-industries/gpui#757, `b2d67705`); crates.io was still at 0.3.0 that day. On 2026-12-19 there was still no newer release, so the copy stays in `vendor/`; use the first gpui release that contains our changes instead. The copy also got one of the two fixes a gpui maintainer added while merging: a failed `RedrawWindow` keeps its request (`registry.rs`). The other, for a frame request that arrives while the app is busy, is not needed here: gpui asks for a frame for every window that still needs one after each update, so a skipped one is made up for (checked with the spike's `frame_probe`, mode `reenter`). Keep its LICENSE-APACHE and mark changed files (Apache-2.0 §4).
- gpui shows a window before drawing it, and before a screen reader can ask what it contains. One that asks in that moment is told "nothing" and does not ask again. So the window is opened hidden and shown by `trix-window/src/opening.rs` once it is complete. `activate_window()` is never used: it presses a made-up Alt key.
- Update `THIRD-PARTY-NOTICES.txt` for gpui's dependencies.

The window's own memory is one file, `%APPDATA%\trix\window.json`, holding the player's volume. Today that number lives in WebView2's storage, so after the update the volume starts at 100 % once. Window size and position are not remembered, as today.

Known facts: the recorder crates compile clean on 1.100.1 (checked 2026-12-18 with a separate target directory); clippy adds 8 style hints (`chunks_exact_to_as_chunks`).

## 6. Screens

Colours from the boards: background `#0D0E11`, surface `#14161A`, raised `#1B1E24` (hover `#232730`), selected segment `#2B303A`, text `#F2F4F7`, dim `#A0A7B4`, faint `#8A93A3`, accent `#3D8BFF` (hover `#5C9DFF`, text on it `#06122B`), live `#0AE7FB` (text `#9FF6FF`), not recording `#FF8A3D` (text `#FFB585`; new, distinct from favourite), favourite `#F5C451`, danger text `#FF7B7B` on a `rgba(255,107,107,.35)` border, hairlines white 6%, control borders white 9%. Fonts: Segoe UI Variable (Windows 11) falling back to Segoe UI (Windows 10). Radii: large areas 14, cards and controls 10, pills full. Icons: Lucide, embedded.

**Title bar** (48 px): logo, tabs Clips / Shots / Settings (the left rail goes away), status pill on the right, window buttons 46 px wide. Windows 11 snap layouts work on the maximise button (gpui maps it to `HTMAXBUTTON`); today's title bar does not support them. Window size stays 1180×760, minimum 880×560.

**Clips**
- Latest clip, large: label "Latest clip · 2 min ago", title, "0:15 · 1920×1200 · 60 fps · 18.4 MB", encoder line, buttons Play, Show in folder, ⋯. No Trim button: it would open the same page as Play (user, 2026-12-21).
- Day-grouped grid below: Today, Yesterday, then dates; each with clip count and total size. Cards: thumbnail with duration badge, favourite star, title, time and size; hover shows play and ⋯.
- Everything today's grid does stays: Select mode with bulk delete, Favourites filter, right-click menu, ⋯ menu (Share, Favourite, Rename, Show in folder, Delete), in-place rename, confirm before delete, Enter opens, Space plays a muted looping preview in the card.
- **Select** and **Favourites** stand at the right of the first day heading, where the mockup has "Newest first". The Select bar floats at the lower edge. The number and size of all clips stand at the end of the list. With the filter on there is no large area.
- Times are written as Windows' region setting says (13:48 or 1:48 PM).
- Empty state names the user's real hotkey.

**Clip page**
- Top row: back to Clips, "4 / 12" counter, previous, next.
- Left: video; below it play/pause, the trim timeline (keyframe ticks, dimmed outside the range, range with two handles, playhead), time, volume, fullscreen; below that "In · Out · selected" and **Export trimmed**.
- Right panel (300 px): date, title, Length / Video / Size / Encoder / Audio, then Share, Favourite, Rename, Show in folder and Delete side by side, in the order of the menu (user, 2026-12-21: Delete looked odd alone at the bottom). While a clip is on its way to Discord, a card stands there instead, and above them once it has arrived (§15).

**Shots**: day-grouped grid like Clips, no large area. One click opens the viewer (today it takes two), with previous and next, copy, show in folder and delete in one row above the picture. A card has Copy and ⋯ on it, so nothing has to be opened for that.

**Settings**: section list on the left (Capture, Audio, Quality, Clips, Trix, Updates; Games joins with §14), a card with "Trix 2.0.0 · Up to date · Check now" under it. On the right, panels of rows: name and help text left, control right. Every field of today's `settings.ts` stays, except "Stats interval":
- Capture: monitor, frame rate, replay buffer (+ RAM estimate), GPU priority, capture method.
- Audio: PC sound, microphone, input device with live level.
- Quality: target bitrate (tiers and custom), peak bitrate, rate control.
- Clips: folder, library limit.
- Trix: clip hotkey with live test, screenshot hotkey, hotkey detection, screenshot sound, clip sound, sound file with test, start with Windows, be ready right after Windows starts, Discord presence, copy diagnostic info.
- Updates: check for updates.

`stats_seconds` stays in `config.toml` and the protocol for other clients; Trix's own window no longer subscribes to statistics at all.

RAM estimate, from the settings alone: about `(replay_seconds + 3) × (bitrate_kbps + 1536) / 8` KB, at most the same with the peak bitrate (peak 0 = 1.5× target; CBR has no higher peak). The recorder keeps 3 s more than asked for, so that a clip can begin on a keyframe, and the sound without compressing it (1,536 kbit/s); neither was counted before 2026-12-23. 15 s at 8,000 kbps → "≈ 21.5 MB of RAM · at most 30.5 MB".

**Others**: first-run wizard, "recorder stopped" screen, update banner and toasts keep today's behaviour in the Studio look.

## 7. Video

Media Foundation's Media Engine plays the MP4, decoded by the graphics card, into a child window placed over the video area in device pixels (tried out in the Phase 0 spike). One player at a time, released when the clip page closes.

**Same as today:** a clip starts playing with sound when it opens and stops at its end; clicking the video plays and pauses; the volume level is remembered across starts, mute is not (§5); stepping to another clip keeps the volume and fullscreen; a clip whose library entry has no duration plays and seeks but cannot be trimmed; an In point after the Out point is named and blocks the export instead of being corrected.

The video window lets the mouse through (`WM_NCHITTEST` answers `HTTRANSPARENT`), so clicks and movement reach the page as usual and keyboard focus never leaves it.

**Nothing can be drawn over the video.** Today the volume popup opens upwards over the picture and the delete dialog sits on top of it. Therefore:
- The video window is cut to the shape of its place, round corners included (`SetWindowRgn`).
- The volume slider opens below the speaker button, horizontally. In fullscreen it is always visible in the bar.
- The buttons beside the video have no tooltips, only names for screen readers. Toasts are as wide as the details panel and appear over its lower end. In fullscreen there are none, as today.
- Deleting asks in the details panel, in place of the buttons: "Delete this clip?" with Keep and Delete, the same words as in the dialog elsewhere. Esc keeps the clip, and no shortcut acts while it asks. The rest of the page can still be used with the mouse; a press there means Keep. In fullscreen, Trix leaves fullscreen first, as today.
- The video is stopped and its file let go before the file is deleted, or Windows would refuse. If it could not be deleted, the clip goes on where it was.

**Fullscreen:** the video with the controls bar at the bottom edge. After two seconds without mouse movement or a key, bar and pointer hide; either brings them back, and any key does. The bar stays while the pointer is on it, while something is being dragged, and while the keyboard is on one of its controls. The picture does not jump: the strip under the bar is cut out of the video window's shape, and what the page draws there shows through. Esc leaves fullscreen; a second Esc goes back to Clips.

**Space preview in the grid:** the same player, muted and looping, over the card. The card first scrolls fully into view, and shows no buttons while it plays. The preview stops on scroll, on a selection change, when a menu, a dialog or a toast opens, when leaving the screen, and when another window becomes the active one: a video that loops behind a game costs it frames.

**Minimised:** the video is taken off, not only paused: a paused one keeps a second Direct3D device, and with it a thread of the graphics driver, busy behind a game. When the window comes back it begins where it was, and plays if it was playing.

**A file that cannot be played** shows its thumbnail, the reason and Show in folder.

**The sound device** is no reason not to play. Without one the Media Engine waits for ever and says nothing, so the player asks Windows first and then plays the clip without its sound; the same if a file has not opened after 5 s. If the engine breaks down while it plays (headset pulled out, graphics driver restarted), it is built anew and goes on where it was, three times at most. The preview in the grid never opens the sound device.

## 8. Keyboard and accessibility

The contract in `2026-08-24-trix-ui-overhaul-design.md` §9 still holds, but shortcuts were added after it was written. This is the full list, read from the code on 2026-12-18. All of it must work identically.

| Where | Keys |
|---|---|
| Clips | Arrows move one card or row, clamped; with Shift they extend the selection. Page Up/Down and Home/End move it too. Nothing is marked at first, and the first arrow only shows where the keys are: on the latest clip. Enter opens. Space previews; in Select mode it ticks the card, with Shift a range. Ctrl+A selects all. The menu key and Shift+F10 open the menu. Delete asks. Esc does one thing at a time: it stops the preview, or leaves Select mode, or takes the mark away. Click selects, double-click opens, Ctrl- and Shift-click start Select mode, a click beside the cards takes the mark away. |
| Clip page | Space plays and pauses. Left/Right step clips; while one is held, the page follows at once and the video waits until the key rests. Up/Down change the volume. `i`/`o` set In/Out from the playhead; In goes back to the keyframe before it, where the recorder will cut, as it does when dragged. Ctrl+E exports. Delete asks. Esc goes back. The wheel over the speaker changes the volume. |
| Trim handles | In: Left/Right by one keyframe. Out: 0.1 s, with Shift 1 s. Home/End go to the ends. |
| Playhead | Left/Right 5 s, with Shift 1 s. Home/End go to the ends. |
| Shots | Arrows, Enter opens the viewer, Delete asks. In the viewer Left/Right step and Esc closes. |
| Rename | Enter saves, Esc cancels; no other shortcut fires. |
| Dialogs | Esc closes, Tab stays inside; nothing behind them reacts. |
| Menus, selects | Up/Down, Enter or Space, Esc, Tab closes. Selects also Home/End. |
| Sliders, steppers | Sliders: arrows, Page Up/Down for ten steps, Home/End. Steppers: Up/Down, Home/End, Enter commits. |
| Settings | The hotkey field swallows the keys it captures. Tab reaches every control in visual order. |

Rules:
- **Ctrl+E must not fire when Alt is down.** Windows reports AltGr as Ctrl+Alt, and on the Turkish Q layout AltGr types characters.
- A focused control owns the keys it uses (a button Space and Enter, a slider its arrows); the page gets the rest.
- New: arrows move across day groups. Moving down into a shorter row lands on its last card.

Accessibility:
- Every control has a role and a label for screen readers (gpui 0.3 provides them through AccessKit, and its Windows backend includes the adapter). Cards read title, length and date; the pill reads its state. No two controls of a screen have the same name: it is "Frame rate: increase" and "More actions for Sunset 1", and not "More" on every card.
- A screen reader reads the whole page, also what has been scrolled away, and can press it. gpui clicks the middle of a control wherever that lies, which may be under the title bar and on another button. So a control that cannot be seen is scrolled into sight first and clicked there (`in_sight.rs`).
- Words that are no control ("Clip 2 of 21", what is selected, the clips folder) are given as a value (`read_out` in `controls.rs`). Windows takes the name of plain text from there, and a label on it is never heard.
- A number can be set by a screen reader too, not only raised and lowered.
- The focus ring shows for keyboard focus only, as today.
- When Windows' animation setting is off, transitions are skipped, as today.

## 9. Updating from 1.x

Facts from the 1.x updater's code, which runs on users' PCs and cannot be changed:
- It reads GitHub `releases/latest` of `tnhnblgl/trix` and offers an update only if the release has both `trix-v{version}-win-x64.zip` and `SHA256SUMS.txt`. Otherwise it says nothing.
- It finds the zip and its line in `SHA256SUMS.txt` by exact name, so a second zip and a second line do no harm. It refuses downloads over 64 MiB.
- The zip must contain `trix.exe`, `trix-daemon.exe` and `trix-ui.exe`; a missing one is refused.
- The unpacked `trix.exe --version` must print exactly `trix {version}`.
- It refuses while recording ("Stop recording before updating Trix.").
- It renames the three programs to `.old`, moves the new ones in, starts `trix-daemon.exe` if the recorder was running, then runs `trix.exe restart-ui --wait-pid {pid}` and exits.

The code is the same in every version from 0.5.3 to 1.6.1; before 1.4.0 it also copies a LICENSE. Older ones cannot update themselves.

So every 2.x release has two zips:
1. For new downloads and for 2.x's own updater: `Trix-{version}-Windows.zip` with `Trix.exe` and `README.txt` only.
2. The bridge zip, named and shaped exactly like 1.6's: `trix.exe` is the new app; `trix-daemon.exe` and `trix-ui.exe` are copies of it, 18 MB in all (the first one: 6 MB). Copies rather than small helper programs, so that there is one file for Defender to know. The release notes say this zip is for automatic updates. Someone who downloads it by hand still gets a working Trix.

The bridge zip ships with every 2.x release for as long as anybody comes from 1.x; without it, 1.x users who update later are never told. The user decides when it goes (2026-12-22). Then a box in the workflow is unticked, and nothing else changes: 2.x never looks at that zip. GitHub counts its downloads, and `scripts/old-updates.ps1` shows them. CI builds both zips.

`Trix.exe` behaviour by file name and arguments:
- as `trix-daemon.exe`: start `Trix.exe --background` beside it and exit;
- as `trix-ui.exe`: start `Trix.exe` beside it and exit;
- `--version`: print `trix {version}` to stdout, also when run hidden with a piped output (it is a windowed program);
- `restart-ui --wait-pid N`: wait for N to exit (bounded wait, as today), migrate, then open the window.

**Migration, on first start, in this order:**
1. If "Start with Windows" points at a `trix-daemon.exe`, in whatever folder, point it at `Trix.exe --background`. (Changed 2026-12-22, it was "in this folder": a zip of 1.x unpacks into a folder with the version in its name, so whoever updates by hand has a new folder, and Windows would go on starting the old recorder.)
2. Ask a running 1.x recorder to shut down and start our own (§3).
3. If `trix-ui.exe` in this folder is of 1.x, replace it with a copy of `Trix.exe`. This covers people who unzip 2.0 over their old folder by hand. It stays, so old shortcuts and taskbar pins still open Trix.
4. Delete `trix-daemon.exe`, the `.old` files and the staging folder.
5. Delete the old window's browser data, `%LOCALAPPDATA%\dev.trix.desktop\EBWebView` (99 MB on this machine), and its parent folder if it is then empty.

All of this happens five seconds after the window came up, and not before (step 2 is the window's own and comes first). 2.0 draws its window in another way than 1.x, and if that fails on somebody's computer, the version they had must still be in the folder. A window that cannot open says so in a message box and names those files.

A step that fails is logged and tried again on the next start; it never stops Trix from opening. Nothing is cleared away while an update is being installed: both use the same folder. Clips, sidecars and `config.toml` stay where they are.

2.x's own updater swaps one file and stops recording itself for a few seconds after the user presses Update, then Trix is ready again. If somebody is reading the program at that moment, a virus scanner above all, it waits for up to two seconds. Asking the user to stop recording first would block every update now that Trix is always ready.

**Rehearsal:** `scripts/update-rehearsal.ps1` runs the updater of 1.6.1 and of 1.3.0, taken out of git with nothing changed but the address, against a server on the same computer that answers like GitHub. All of it passed on 2026-12-22, a failed update and unzipping by hand included.

**Release gate:** the rehearsal above. Doing it once more through GitHub, from a temporary repository, was planned as well; the user decided against that on 2026-12-23. Instead, the user's own 1.6.1 is the first to update once 2.0 is published, so that a release that fails there can be taken back at once.

## 10. Performance limits

Measured on this machine with a release build and the spike's scripts, which became `scripts/measure-window.ps1`. Start each fresh exe once before timing it: Windows scans new programs for about a second. Missing a limit blocks the release.

| | Limit | Today |
|---|---|---|
| Window idle, visible | ≤ 4 M cycles/s | 7.7 |
| Window minimised | ≤ 4 M cycles/s | 4.9 |
| Window memory, 200 clips | ≤ 100 MB | 372–388 MB |
| Start to content, warm | ≤ 0.5 s | 0.5–0.8 s |
| Playing a clip | ≤ 350 M cycles/s | not measured (spike 320–336, Edge 350–480) |
| Recorder memory, window closed | ≤ today + 2 MB | 89 MB on NVIDIA, 175 MB on Intel |
| Dropped capture frames, window open | no more than today | 0 of 3,478 on NVIDIA, 0 of 3,128 on Intel |

The window's rows come from `scripts/measure-window.ps1`, the last two from `scripts/recorder-cost.ps1` (1.6.1, 60 s per phase, 1920x1200 at 60 fps). Compare only runs on the same graphics card: most of that memory belongs to the graphics driver.

**What is counted is time.** Windows counts 2.4 G cycles a second for a thread that works, however fast the processor runs at that moment. The same work needs a third more of them on a small core, and about a tenth more on a day on which the processor is slower: the build that had needed 326 M for a clip on its page on 2026-12-22 needed 336 and 361 M the day after. So `measure-window.ps1` holds a row that is over its limit against what the parts that are not Trix need at the same moment. That is one thread of the graphics driver for each Direct3D device, which runs in every such program (1.1–2.9 M), or Windows' decoder while a clip plays: 4.3 times that in the list, 5.8–6.1 times on the page. Only if this is as usual does the row pass, and the script names it. The limits themselves stay as they are.

**Time it the way users open it.** Windows 11 runs an app that nobody can see on the small cores, slowly, and everything it starts as well: the same work takes 90 ms there instead of 14. A Trix opened by a double click is such an app as soon as its window is closed. The window that a click on the tray icon starts therefore took 1.05 s, twice the limit, and the user noticed it, not the scripts below: what a script starts always runs at full speed. Now the recorder starts the window at full speed, the window asks for it too, for all other ways to open it, and gives it back 5 s after it has opened (`trix-daemon/src/speed.rs`). Timed on the user's own Trix on 2026-12-22: 0.18–0.21 s, nine times out of nine, 0.13 s of it for NVIDIA's driver to load. The recorder stays on the small cores, where it takes nothing from the game: 1.75 % of one of them, against 0.78 % of a big one. So `recorder-cost.ps1` measures its CPU time and lost frames there as well, in its last phase (since 2026-12-23). It puts the recorder on the small cores itself, because Windows never does that to what a script starts, and what Explorer starts would run with the user's own settings. While the screen changed all the time, no frame was lost there:

| 2026-12-23, 15 s each | NVIDIA | Intel |
|---|---|---|
| Work for one frame, full speed | p50 ≤ 0.5 ms, p99 ≤ 1 ms, at most 1.6 ms | p50 ≤ 1 ms, p99 ≤ 2 ms, at most 4.8 ms |
| Work for one frame, small cores | p50 ≤ 1 ms, p99 ≤ 2 ms, at most 2.8 ms | p50 ≤ 2 ms, p99 ≤ 4 ms, at most 8.7 ms |
| Processor, small cores | 168 M cycles/s, 7 % of one of them | 263 M cycles/s, 11 % of one of them |
| Lost frames, small cores | 0 of 846 | 0 of 797 |

**After step 3** (empty window, NVIDIA): content after 0.2 s, 57 MB; visible 2.8–3.4 M and minimised 2.0–3.3 M cycles/s, which sometimes was just over the first limit of 3 M. 1.8–2.5 M of that is a thread of NVIDIA's driver that runs in every program with a Direct3D device; Trix itself needs about 0.5 M, and nothing Trix can ask Direct3D for removes the rest. So the user raised both idle limits to 4 M.

**After step 4** (200 clips, NVIDIA): clips and pictures after 0.24 s; 67 MB just opened, 73 MB after scrolling through all of them, 90 MB after a preview; visible 1.7 M, minimised 1.6 M cycles/s; a clip playing in the list 238 M. Memory means the working set, here and in the table. While a clip plays it is 135 MB, and the graphics driver gives that back only some seconds after its end.

**After step 8** (200 clips and 60 screenshots, `scripts/window-gates.ps1` on 2026-12-22) every limit was kept. **With everything in it** (per-game settings and sharing, 2026-12-23) they are as well, but for a clip that plays on its page: 2 M over its limit, for the reason above. Measured in turns with the build of the day before, both cost the same.

| | 2.0, step 8 | 2.0, everything | 1.6.1 |
|---|---|---|---|
| Window idle, visible | 2.3 M cycles/s | 2.6 | 7.7 |
| Window minimised | 2.4 M cycles/s, with a clip open 1.9 | 2.8, with a clip open 3.6 | 4.9 |
| Window memory | 68 MB just opened, 75 MB after scrolling through all clips, 90–98 MB after videos, all screenshots and the settings | 68 MB, 74 MB, 93–98 MB | 372–388 MB |
| Start to content, warm | 0.26 s | 0.22 s | 0.5–0.8 s |
| Playing a clip | 231 M cycles/s in the list, 326 M on its page | 269 and 352 | not measured |
| Recorder memory, recording | 88.2 MB on NVIDIA, 176.8–177.6 MB on Intel | 88.9 MB, 174.6 MB | 88.8 MB, 174.7–177.3 MB |
| Dropped capture frames, window open | 0 of 1,682 on NVIDIA, 0 of 1,662 on Intel | 0 of 1,725, 0 of 1,610 | 0 |

- While something large is shown, memory is above that: 142 MB with a clip playing, 106 MB with a screenshot open. The graphics driver gives it back within about 15 s of its end.
- **A clip that is paused on its page has a limit of its own, 6.5 M cycles/s.** It costs 4.1–4.9 M: an open video is a second Direct3D device, and NVIDIA's driver runs a thread for each. Measured thread by thread, 3.6 of 4.1 M are those two, and 0.5 M is Trix.
- The level of the microphone costs 49 M cycles/s, only while it can be seen.
- What the recorder needs on Intel differs by up to 3 MB from one run to the next, with 1.6.1 as well. So `window-gates.ps1` measures 1.6.1 right after a run that is over the limit, and compares with that.

While minimised the window draws nothing and asks for nothing; the microphone level is read only while Settings → Audio is visible. Idle frames depend on our gpui patch (§5).

## 11. Testing

- **Rules:** every TypeScript test of the ported rules becomes a Rust test in `trix-window::model` (268 cases, 2,929 lines today, less the few that test web-only code), plus tests for day grouping, the RAM estimate, the states in §4 and the key table in §8.
- **Recorder:** tests for the states, the retry, the lost engine and the new events, next to the existing ones in `trix-daemon`.
- **Window and recorder together:** `views/with_recorder.rs` opens the window, invisibly, on the recorder of a built `Trix.exe`, and looks at what that has written to disk afterwards. In all other window tests the recorder is made up. It is asked for by name (`cargo test -p trix-window with_recorder -- --ignored`) and records nothing.
- **Client:** today's 85 Rust tests of the pipe, supervisor and updater move with the code.
- **Migration:** each step of §9 tested against a temporary folder; the real update rehearsed (§9).
- **Screens:** real data on this machine at 100 %, 125 % and 150 % scaling, compared with the boards, then a hand test by the user from a short list written with each step.
- **Recorder after the toolchain move:** real clips (step 1 below).

## 12. Build order

Each step ends with something the user can try, and waits for their go-ahead.

1. **Toolchain and recorder.** Rust 1.100.1 pinned for the repo and CI. Re-verify the recorder with real clips: replay, clip, screenshot, PC sound, microphone, Intel and NVIDIA, Windows Graphics Capture and Desktop Duplication. Fix the unnoticed dead engine (§4). Measure today's recorder for §10.
2. **Shared client.** `trix-client` out of `trix-ui`; the old UI runs on it unchanged.
3. **The empty app.** `Trix.exe` with both roles, title bar, states and pill, recorder supervision, tray menu. Usable beside the old UI. New logo and new tray icon (§2): drafts first, the user chooses.
4. **Clips.** Latest clip, grid by day, menus, Select mode, rename, preview.
5. **Clip page.** Player, trimming, export, fullscreen. The uncertain parts first, because §7 has a fallback for each: mouse through the video window, and the cropped strip in fullscreen.
6. **The rest.** Settings, Shots, first run, recorder-stopped screen, update banner, toasts. New clip sound (§2): several alternatives to listen to, the user chooses.
7. **Switching over.** Migration, 2.x updater, both zips in CI, rehearsal from 1.6.1.
8. **Proof.** Limits in §10, the key table in §8, and a side-by-side parity check of every screen.

Then per-game settings and uploads, each with its own spec. The Tauri UI with its Node build (`trix-ui`) was to be deleted in the 2.0 release commit; at the user's request it went on 2026-12-22 already, together with the spikes and the finished plans of 1.x. `c0cf363` is the last commit that has them. All of this is built on its own branch; `master` stays at 1.6.1 until 2.0 is released, so an urgent fix for today's users would still be possible.

## 13. Release checklist

- Submit every release's `Trix.exe` to Microsoft for false-positive review (the user does this; a Microsoft account is needed). Reason: on 2026-11-18 Defender quarantined `trix-ui.exe` on the user's machine as `Trojan:Win32/Bearfoos.A!ml`, and Trix is unsigned (SignPath declined). With one exe, a quarantine removes the whole app.
- The version: `2.0.0` in `Cargo.toml` since 2026-12-23. The `daemon-smoke` and `arm-cycle-leak` gates run `Trix.exe --background` since 2026-12-23; `protocol-smoke` has become part of `daemon-smoke`.
- `scripts/window-gates.ps1`: everything that needs the screen, since 2026-12-23 also the gates of the recorder. They passed that day.
- No trial of the workflow (the user, 2026-12-23): the real run only drafts a release as well, and the user looks at the draft before publishing it. Right after that, the user's own 1.6.1 updates first (§9).
- `docs/ship/README.txt` is written for 2.0 (2026-12-22). Its "about a quarter of the memory" holds: 68–98 MB against 372–388 MB (§10). Per-game settings and sharing are in it.
- Decide about code signing before 2.0. Not part of this design; it is the user's decision and may cost money.
- README: written for 2.0 on 2026-12-23, with its size (14.3 MB for the one program, 6.5 MB as a zip; the three of 1.6.1 are 8.7 MB), the measurements of §10 and the threads the code really has.
- Both zips, `SHA256SUMS.txt` covering both, version info and icon in the exe.
- The new logo everywhere the old one is: exe icon, title bar, README, and the Discord application that the profile card takes its picture from (the user uploads it there). Done on 2026-12-23.

## 14. Per-game settings — own spec, built

Design, approved on 2026-12-22: `2026-12-22-trix-per-game-settings-design.md`. It departs from this outline in one point: the program in front is looked up once a second instead of being told by a hook. The outline:

- Settings → Games. Add a game from the running programs or by choosing its file. Match by exe name; keep a display name and icon.
- Per game, each "Default" or a value: replay seconds, quality (bitrate, peak, rate control), frame rate, microphone level, PC sound level, capture method. The RAM estimate shows there too.
- The profile applies when the game first comes to the front and lasts while the game runs; switching to the desktop and back changes nothing. If two games with profiles run, the one in front wins.
- Frame rate, quality, seconds and capture method need a new capture session, which clears the buffer. So after the game closes, wait for the buffer length before returning to the defaults: the last moment stays clippable. Levels change live (a change to or from 0 needs a new session).
- The pill shows the game: "Ready · Valorant". New clips get the game's name as title; `ClipMeta` gains an optional `game` field.
- Detection only looks at the program name of the front window (a `SetWinEventHook` foreground event, no polling). No reading of game memory, nothing loaded into the game: safe with anti-cheat.
- "Game sound" means today's PC sound (the whole PC). Recording only the game's own sound is a separate, bigger feature, out of scope.

## 15. Upload services — own spec, Discord built

Design, approved on 2026-12-23: `2026-12-23-trix-discord-sharing-design.md`. It departs from this outline in two points: a clip that does not fit can be shrunk as well as trimmed, and an upload goes on when the window closes. The outline:

- Nothing uploads by itself; only the Share button on a clip uploads.
- Each service is a small module (name, size limit, sign-in, send, delete), so more can be added.
- **First: Discord webhook.** The user creates a webhook in a server where they may manage webhooks and pastes its address into Trix. The clip is posted to that channel under the webhook's name and plays there. No direct messages. Trix can delete a post it sent: `DELETE /webhooks/{id}/{token}/messages/{message_id}`.
- Limit 20 MiB per file by default, more with server boosts ([Discord docs](https://docs.discord.com/developers/reference)). A default 15-second clip is about 20 MB, so right at the limit; when a clip does not fit, say so and offer trimming. Automatic shrinking can come later.
- Treat the webhook address like a password: never in diagnostic info, hidden in the UI after saving.
- Next candidates: YouTube (uploads from unaudited API projects are locked to private; apply for Google's audit early), OneDrive (the user's own account, resumable uploads).
- Rejected: Streamable (API is read-only), Catbox (its FAQ lists Turkey as blocked and charges $5 to remove an anonymous file), anonymous file hosts in general (an unsigned exe contacting them may alarm Defender).
- Open for its spec: whether an upload keeps going when the window closes, and uploading while a game runs.

## 16. Not in 2.0

Filmstrip in the trim bar, a sort menu, a light theme, other UI languages, recording only the game's sound, remembering window size and position, upload services beyond Discord.
