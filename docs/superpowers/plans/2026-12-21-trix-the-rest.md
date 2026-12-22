# The rest — implementation plan

Step 6 of `docs/superpowers/specs/2026-12-18-trix-native-app-design.md` §12. Executed inline, in this order. Nothing is committed until the user asks.

**Goal:** `Trix.exe` does everything the old window does: Settings, Shots, first run, updates. After this step only the switch from 1.x (step 7) and the proof (step 8) are left.

**Architecture:** As in steps 4 and 5. The rules are plain Rust in `trix-window::model`, ported from the TypeScript together with their tests. Each screen is one gpui entity that owns its model and asks the recorder on a background thread. What reaches outside the window (update server, file dialogs, keyboard state) sits behind `World`, so tests bring their own.

## Constraints

- `trix-window` depends on `trix-client` and `trix-proto`, never on `trix-core`, `trix-daemon` or Tauri (`scripts/ui-isolation.ps1`).
- No `unwrap`, `json!` or panicking index on a path a pipe message or a click reaches (`panic = "abort"`). Zero warnings, clippy included.
- UI text in English, dark only. Texts of `lib/settings.ts` word for word, except where they say "armed" (spec §4).
- Limits (§10): Settings open and idle ≤ 4 M cycles/s, except while the level meter is on screen.
- The user works on this computer: no test opens a visible window, takes the focus, records the screen or makes a sound without being announced. The check in the real window (steps 5 and 6 together) comes last, after asking.

## Decisions made while planning

1. **The recorder restarts itself after a setting change**, not the window with `disarm` and `arm` as spec §4 says. The window asks for it with `"restart": true` in `config.set`. Closing the window right after a change then loses nothing, the pill does not flash Paused, and per-game settings will need the same thing. The recorder compares the settings its recording was opened with to those in force, so a setting that is changed back within the second does not clear the last seconds for nothing. Told to the user on 2026-12-21.
2. **Changes are sent one at a time**, in the order they were made. A later change of the same key replaces one that is still waiting. Quick clicks on a stepper cannot arrive in the wrong order, and what the control shows is always the newest value.
3. **Our own file dialogs in the window** instead of the recorder's (`folder.pick`, `sound.pick`) and gpui's. The recorder's belongs to another process and opens behind the window; gpui's has no title, no start folder and no filter.
4. **The hotkey field asks Windows which keys are down.** gpui gives Shift+1 as `!`, and on a Turkish keyboard ı and i as the same key.
5. **A hotkey is saved as soon as it is pressed**, without a Save button; Esc or going elsewhere leaves it as it was. The field says what cannot be used: only A–Z, 0–9 and F1–F24, and a letter or digit only together with Ctrl, Alt or Win. The old window takes every key and shows the recorder's error after Save.
6. **The level meter runs only while it is on screen**: scrolled out of sight, minimised or without a recorder it asks for nothing.
7. **One long Settings page.** The list on the left scrolls to a section and marks the one that is in view. Six separate pages would hide most of 23 settings behind clicks.
8. **During the first run there are no tabs and no pill.** The recorder is idle on purpose; a pill saying "Not recording" would be a false alarm.
9. **While an update installs, the recorder going away is not a fault.** No stopped screen, no restart by the window.
10. **No line for settings the window does not know.** A test compares its rows with the recorder's `Config` instead, so the build fails before such a setting could ship.
11. **One click opens a screenshot.** The old window selects it first and opens it with a second click; here selecting has no other use. Copy, Show in folder and Delete are on the card as well.
12. **Nothing out of sight is clicked** (found while writing the gate). A screen reader reads the whole Settings page, and gpui clicks where the middle of a control is, also when that lies under the title bar. `in_sight.rs` scrolls to the control first. gpui also does not know "open" for lists; that is a click now.

## Files

| | |
|---|---|
| `trix-proto/src/command.rs` | `ConfigSet { values, restart }` |
| `trix-daemon/src/{recorder,state,dispatch}.rs` | restart after a change, event `restarted`, `config_file_exists` in `status` |
| `src/model/settings.rs` | new: sections and rows as data, bounds, tiers, RAM estimate, what a list offers |
| `src/model/preferences.rs` | new: the settings as shown, and the queue of changes on their way |
| `src/model/hotkey.rs` | new: a combination from the keys that are down |
| `src/model/controls.rs` | new: arithmetic of stepper, slider and select |
| `src/model/level.rs` | new: what the microphone meter shows and says |
| `src/model/shots.rs` | new: the pages of screenshots, the viewer's place, deleting |
| `src/model/updates.rs` | new: looking, downloading, installing, and their words |
| `src/model/first_run.rs` | new: the three steps |
| `src/model/{recorder,keys,toasts,text,time}.rs` | set-up and updating; keys of Shots; new toasts and words |
| `src/dialogs.rs`, `src/keyboard.rs`, `src/updater.rs` | new: the seams to Windows and to `trix-client`'s updater |
| `src/views/{choices,hotkey_field}.rs` | new: switch, choices side by side, button of a list, path box; the hotkey field |
| `src/views/{prefs,updating,diagnostics}.rs` | new: the settings and the update as the whole window knows them; the text for a bug report |
| `src/views/{gallery,thumbs,fitted,pager}.rs` | what Clips and Shots have in common, taken out of `views/clips` |
| `src/views/in_sight.rs` | new: what is pressed by a screen reader is scrolled into sight first |
| `src/views/settings/{mod,row,number,microphone}.rs` | new: the page |
| `src/views/shots/{mod,list,viewer}.rs` | new: grid and viewer |
| `src/views/first_run.rs` | new |
| `src/views/{shell,title_bar,menu,icons,theme}.rs`, `src/{world,stand_in,lib}.rs` | wiring |
| `src/views/placeholder.rs` | gone |

## Task 1 — the recorder restarts by itself

- [x] `config.set {"values": …, "restart": true}`; `restart` must be a bool and exists only in the `values` form; `requires_rearm` is answered as before.
- [x] `Session` keeps the `Config` it was opened with; `outdated(&Config)` names the settings that ask for another recording. Test: exactly the keys of `REQUIRES_REARM`, plus a level that crosses zero.
- [x] One second after the last such change the recording is started anew, under one lock, without passing through `paused`; then the event `restarted {}`. If it fails, the usual `not_recording` and its retries.
- [x] Tests with the fake recordings of `watch.rs`: restarted once after several changes; not for a setting changed back; not for one that applies at once; not while paused; not without `restart`; a failure is reported and repaired.
- [x] `status` gains `config_file_exists`.
- [x] Protocol text (2026-07-26 spec §4), spec §4.

## Task 2 — the rules

Each file with the ported tests of its TypeScript origin.

- [x] `settings.rs`: rows in the order of spec §6 with today's names, help, options and bounds; RAM estimate; hotkey problem.
- [x] `preferences.rs`: shown value = waiting, else on its way, else the recorder's; one request at a time; a refusal brings the old value back and says why; `autostart` on takes `auto_arm` along.
- [x] `hotkey.rs`, `controls.rs`, `level.rs`.
- [x] `shots.rs`: pages, new and deleted ones, a moved folder, reconnecting; selection; viewer; question.
- [x] `updates.rs`: one automatic look per start, silent if it fails; looking by hand; progress; failure with the way by hand.
- [x] `first_run.rs`; `recorder.rs`: set-up keeps the recorder idle, and an update that installs keeps the window calm.
- [x] `keys.rs`: Shots and viewer.

## Task 3 — controls and seams

- [x] Switch, stepper, select, segmented control, hotkey field, path box, level meter: mouse, keys of spec §8, roles and values for screen readers.
- [x] `dialogs.rs`: folder and sound file, owned by our window, on their own thread; `Choose folder` of the problem bar uses it too.
- [x] `keyboard.rs`, `updater.rs`.

## Task 4 — Settings

- [x] The page as on the board; section list; card with version and "Check now".
- [x] Every row saves at once; toast "Applied. Recording restarted, so the last seconds were cleared." on `restarted`.
- [x] Hotkeys: live test of the clip hotkey, both sentences for a dead one, "Windows would not give Trix …".
- [x] Input device with Refresh and level.
- [x] "Choose monitor" of the problem bar opens Settings at Monitor.

## Task 5 — Shots

- [x] Grid by day; click, keys, menu, delete with question.
- [x] Viewer: the picture whole and sharp, "4 / 12", previous and next, Copy, Show in folder, Delete, Esc.

## Task 6 — first run and updates

- [x] The three steps; hotkey test; folder; finishing arms the recorder.
- [x] Update line under the title bar; pill "Updating…"; the window closes when the new build starts.
- [x] `placeholder.rs` goes.

## Task 7 — proof

- [x] Window tests for each line of Tasks 3–6 that a click or a key can reach. Pictures at 100, 125 and 150 % and at the smallest size, compared with the board.
- [x] clippy, fmt, all tests (903 Rust, 268 frontend), release build, `ui-isolation.ps1`.
- [x] The window on the real recorder, without a screen or a recording (`views/with_recorder.rs`): clips, page, export, screenshots, settings, hotkey, first run.
- [x] README test count, specs, this plan's results, memory.
- [x] Clip sound: six alternatives, each with a sound for screenshots, on a private page. The user chose "İki nota" on 2026-12-21, for both. `trix-core/examples/make-sounds.rs` writes exactly the files they heard; it replaces `make-chime.rs` and `make-shot-sound.rs`. The tests of `trix-daemon` no longer play anything.
- [ ] The real window, steps 5 and 6 together: `app-smoke.ps1 -Mouse` with Settings, Shots and first run, `measure-window.ps1`. Spec §10. Asked on 2026-12-21: not now, so it waits for the very end. Until then nobody has measured what the new screens cost.
- [x] Report to the user in Turkish, with a short hand test.
