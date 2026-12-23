# Switching over — implementation plan

Step 7 of `docs/superpowers/specs/2026-12-18-trix-native-app-design.md` §12, design in §9. Executed inline, in this order. Nothing is committed until the user asks.

**Goal:** whoever has Trix 1.x gets 2.0 by pressing Update in their old window, without losing a clip, a setting or a shortcut. 2.x updates itself. CI builds everything a release needs.

**Architecture:** `Trix.exe` decides what it is from its file name and its arguments (`trix-app/src/role.rs`). The updater of `trix-client` knows one program instead of three. What 1.x leaves behind is cleared away by `trix-app/src/leftovers.rs`, and only once the new window is on the screen.

## What runs on users' computers and cannot be changed

The updater's code is the same from 0.5.3 to 1.6.1. The only difference: before 1.4.0 it also copies a LICENSE, if there is one. Versions before 0.5.3 cannot update themselves at all. So two rehearsals, with the code of 1.6.1 and of 1.3.0, cover everybody.

## Constraints

- As in the plans before: `trix-window` never links the recorder; no `unwrap`, `json!` or panicking index on a path a user reaches; zero warnings; English UI.
- No test touches the real `Run` key, the real `%APPDATA%`, `%LOCALAPPDATA%` or an installed Trix. No visible window, no recording, no sound without asking. The check in the real window still comes last.
- Everything only 1.x needs can be taken out again without touching 2.x's own update. The user will drop the second zip once everybody has moved (2026-12-22).

## Decisions made while planning

1. **The old programs go only once the new window is on the screen.** 1.x clears up before it opens. 2.0 draws its window in a different way, and if that fails on somebody's computer, the version they had must still be there.
2. **A window that cannot open says so.** gpui ends the program without a word if there is no usable Direct3D. The window role shows a message box for every panic and names the files of the version before, if they are still there.
3. **"Start with Windows" moves over from any 1.x recorder**, not only from one in this folder (spec §9 said: this folder). Zips before 2.0 unpack into a folder with the version in its name, so whoever updates by hand has a new folder. Windows would go on starting the old recorder at every login.
4. **A 2.x copy is recognised by its version resource** (`OriginalFilename` "Trix.exe", which no 1.x program has) and not by a version number.
5. **A stand-in without a `Trix.exe` beside it is Trix.** `trix-ui.exe` alone still opens the window.
6. **2.x does not ask to stop recording.** Update stops the recorder, exchanges the one program and starts the new recorder. If anything fails, the old one runs again.
7. **The second zip is made in the packaging half**, from the one `Trix.exe`. So signing has one file to sign, and leaving that zip out is one switch: `-WithoutTrix1`, a check box in the workflow.
8. **Nothing is cleared away during an update.** Found while writing the rehearsal: somebody who presses Update right after the window has opened is still downloading when the five seconds are over, and the clearing up would have deleted the download.
9. **`Update` says what it costs:** "Updating pauses recording for a few seconds."
10. **This branch calls itself `2.0.0-dev`.** It is older than `2.0.0`, so a computer with a trial build is offered the real one.

## Files

| | |
|---|---|
| `trix-app/src/{main,role}.rs` | which part of Trix this start is; `restart-ui`; stand-ins |
| `trix-app/src/leftovers.rs` | new: what 1.x and the last update left behind |
| `trix-app/Cargo.toml` | the program is called `Trix` |
| `trix-app/examples/no_window.rs` | new: `Trix.exe` without its window, for the rehearsal |
| `trix-daemon/src/autostart.rs` | `take_over` |
| `trix-window/src/lib.rs` | `run(recorder, opened)`; `trouble.rs`: the message box |
| `trix-client/src/update/{mod,check,swap}.rs` | one program, its own zip, no refusal while recording |
| `trix-cli` | the program is called `trix-cli`; `restart-ui` goes |
| `scripts/ship-zip.ps1`, `.github/workflows/release.yml` | both zips; no Node, no Tauri |
| `scripts/update-rehearsal.ps1`, `scripts/update-rehearsal/` | new: the updates, with the code users run |
| `scripts/old-updates.ps1` | new: how often the second zip is still downloaded |
| `docs/ship/README.txt` | for 2.0 |

## Task 1 — one program, several names

- [x] `role.rs` with tests: `--version`; `--background`; `restart-ui --wait-pid N`; the names `trix-daemon.exe` and `trix-ui.exe`, with and without `Trix.exe` beside them, in any case.
- [x] A stand-in starts the real one, hands on the right to come to the front, and ends.
- [x] `restart-ui` moves from the CLI: waits for the old window for at most 60 s, 2 s if Windows will not show the process.
- [x] The CLI becomes `trix-cli.exe`, the app `Trix.exe`; scripts and README follow. Version `2.0.0-dev`.
- [x] The message box.

## Task 2 — the updater of 2.x

- [x] `check.rs`: `Trix-{version}-Windows.zip`.
- [x] `swap.rs`: one program; a failed rename leaves the old one in place, a failed rollback says what to rename.
- [x] `mod.rs`: recording is no reason to refuse; the recorder is started again after a success (the new one) and after a failure (the old one).
- [x] The old window (`trix-ui`) still builds. Its own updating no longer matters: it is not shipped again.

## Task 3 — what 1.x leaves behind

- [x] `autostart::take_over`, tested in a key of its own.
- [x] `leftovers.rs`, tested in a folder of its own: autostart first, and `trix-daemon.exe` stays if that failed; a 1.x `trix-ui.exe` becomes a copy of `Trix.exe`; `trix-daemon.exe`, `*.old` and the staging folder go; the old window's browser data goes unless something still uses it.
- [x] It runs five seconds after the window came up, away from the thread that draws. What fails is tried again on the next start.
- [x] Never where cargo builds.

## Task 4 — the zips

- [x] `ship-zip.ps1`: stages `Trix\Trix.exe` and `README.txt`; packs `Trix-{version}-Windows.zip`; packs `trix-v{version}-win-x64.zip` from the same file under three names; checks both the way the updaters will, 64 MiB limit included; one `SHA256SUMS.txt` with both.
- [x] `release.yml`: the same two halves, the check box, a draft with both zips and a first line saying which one to download.
- [x] `old-updates.ps1`.
- [x] `docs/ship/README.txt` for 2.0.
- [x] `notices.ps1` writes `THIRD-PARTY-NOTICES.txt` from what is linked into the program (spec §5), and `ship-zip.ps1` refuses a zip while it is out of date.

## Task 5 — the rehearsal

`update-rehearsal.ps1` builds the updater of a 1.x tag as it is, with nothing changed but the address, and a server on this computer that answers like GitHub. In a scratch folder with the real programs of 1.6.1:

- [x] 1.6.1 updates itself to this build: programs, README, recorder running again, leftovers gone, settings and clips untouched.
- [x] The same with the updater of 1.3.0.
- [x] The same while the recorder is off: it stays off until the window comes.
- [x] A failed exchange: 1.6.1 is back, with its recorder.
- [x] Unzipped by hand over a 1.6.1 folder whose recorder is running.
- [x] 2.x to a newer 2.x while the recorder runs, and a failed one.
- [x] The second zip left out: 1.6.1 finds nothing and says nothing; 2.x still updates.

The window itself is left out of these (`examples/no_window.rs`); `-Window` brings it in, after asking.

Results on 2026-12-22: 63 checks, all passed, in a minute and a half. The update from 1.x ends with `Trix.exe`, `trix-ui.exe`, the new README and whatever else the user had in there.

## Task 6 — proof

907 Rust tests, clippy and fmt clean. The zips are 6.1 and 18.3 MB. The workflow has not been run on GitHub, because that needs a push.

- [x] All tests, clippy, fmt, `ui-isolation.ps1`, release build, `with_recorder`.
- [x] README, spec §9, memory, this plan's results.
- [x] Report to the user in Turkish, with a short hand test.
- [x] The rehearsal with the real window: in step 8, 29 checks passed.
- [x] Before the release: once through GitHub, with a temporary repository. Dropped by the user on 2026-12-23 (spec §9).
