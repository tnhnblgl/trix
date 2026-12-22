# Clip page — implementation plan

Step 5 of `docs/superpowers/specs/2026-12-18-trix-native-app-design.md` §12. Executed inline, in this order. Nothing is committed until the user asks.

**Goal:** Opening a clip plays it, and everything the old clip page does works: trim and export, volume, fullscreen, stepping through the clips, favourite, rename, show in folder, delete.

**Architecture:** The rules are plain Rust in `trix-window::model` (`playback`, `trim`, `volume`, `keys`, additions to `library`). `Clips` goes on owning the library and draws the head row and the details panel. A second entity, `Stage` in `views/stage/`, owns the video with its controls, also in fullscreen. The Media Engine stays on the player's own thread; the page sends it orders and hears back.

## Constraints

- `trix-window` depends on `trix-client` and `trix-proto`, never on `trix-core`, `trix-daemon` or Tauri (`scripts/ui-isolation.ps1`).
- No `unwrap`, `json!` or panicking index on a path a pipe message or a click reaches (`panic = "abort"`). Zero warnings, clippy included.
- UI text in English, dark only. Colours, sizes and texts from spec §6, §7 and the board `ClipPage`.
- Limits (§10): playing ≤ 350 M cycles/s, idle and minimised ≤ 4 M, memory ≤ 100 MB with 200 clips.
- The user works on this computer: tests that open a visible window, take the focus or record the screen are announced and kept for the end. No test makes a sound.

## Tried first

Spec §12 wants the uncertain parts first. A trial with the real Media Engine in a window off the screen, muted, gave:

| Question | Answer |
|---|---|
| Does the mouse reach the page through the video? | Yes: Windows names the window under it, and the engine makes no windows of its own inside |
| Can the video give up a strip at its lower end without the picture jumping? | Yes. Not by cropping the source as §7 says, but by cutting the strip out of the window's shape (`SetWindowRgn`): not one pixel above it changes, and what the page draws there shows |
| Does a paused picture follow a new size? | Yes, with one `UpdateVideoStream` |
| Seeking while paused | 3–8 ms until the new picture is there |
| Play at the end | starts over by itself |

## Decisions made while planning

1. **Trim handles lie outside the range**, in 12 px of margin on both sides of the band. They never cover what they mark, and lie side by side when the range is empty. On the board they lie inside.
2. **`i` snaps back to the keyframe too**, as dragging does. Today the In point says 5.7 and the export begins at 5.0. If the keyframes arrive later than the In point, it snaps then.
3. **While the playhead is dragged the video stands still** and shows the picture under it; afterwards it goes on if it was playing.
4. **A press with the mouse leaves the keyboard on the page.** Today Space presses the button that was clicked last once more.
5. **In fullscreen** the bar also stays while the pointer is on it or something is being dragged: otherwise the next click would meet the video instead of the button. Toasts are not shown there, as today.
6. **The buttons of the delete question are called Keep and Delete** here as well. Two words for the same button in one program would be one too many.
7. **The volume level is kept in `%APPDATA%\trix\window.json`**, beside the recorder's `config.toml`. Today's level lives inside WebView2 and cannot be taken over, so 2.0 starts once at 100. Mute lasts until the window closes.
8. **No sound device is no reason not to play**: without one the Media Engine waits for ever and says nothing, so the player asks Windows first and then opens the clip without its sound track (`video/silent.rs`). The same if the engine has not opened the file after 5 s. If it breaks down while playing (headset pulled out, graphics driver restarted) it is built anew and goes on where it was, three times at most.
9. **The file is let go before it is deleted.** Windows would refuse to delete it otherwise.
10. **Holding Left or Right does not open thirty videos a second**: the page follows at once, the video waits until the key rests.
11. The preview in the list does not touch the sound device any more. Muting is not enough, the engine opens it all the same; so the preview gets the file without its sound track too.

## Files

| | |
|---|---|
| `src/model/playback.rs` | new: what the video is to do, and what the playhead shows |
| `src/model/trim.rs` | new: In, Out, keyframes, ticks, the clock |
| `src/model/volume.rs` | new: level, mute, steps, icon |
| `src/model/keys.rs` | `OnPage` |
| `src/model/library.rs` | `step`, `export`, keyframes |
| `src/memory.rs` | new: the volume from one start to the next |
| `src/pointer.rs` | new: hides the mouse pointer |
| `src/video/{mod,player,surface}.rs` | with sound, pause, seek, volume, position, strip |
| `src/video/silent.rs` | new: a clip without its sound track |
| `src/views/slider.rs` | new: horizontal slider; Settings will use it too |
| `src/views/stage/{mod,film,screen,band,speaker,fullscreen}.rs` | new: video, transport, trimming, fullscreen |
| `src/views/clips/{page,details}.rs` | new: head row and details panel; replace `src/views/clip_page.rs` |
| `src/views/{confirm,controls,icons,shell,theme,toasts}.rs` | the question in the panel, round and bare buttons, new icons, fullscreen, place of the toasts |
| `src/{stand_in,world,lib}.rs` | keyframes and export of the stand-in, the new orders of its videos, the memory |
| `scripts/{app-smoke,measure-window,sample-library}.ps1`, `src/video/sample.rs` | the page in the real window, with `-Mouse` also the real mouse; silent sound track in the samples |
| `scripts/build-app.ps1` | says that the program is up to date when only a test has changed, which cargo does not write down |

## Task 1 — rules

- [x] `trim`: every case of `timeline.test.ts`; `trimRangeError`; late keyframes; ticks that would stand closer than 5 px are left out.
- [x] `volume`: every case of `volume.test.ts`.
- [x] `playback`: plays at once, stops at the end, starts over from there; pause, seek, drag, minimise and come back; a position from before the last seek is ignored.
- [x] `keys`: the Clip page row of spec §8; Ctrl+E not with Alt; nothing with Win.
- [x] `library`: step and its ends; export with its arguments, one at a time, with the message when the sound was lost; a keyframe answer of another clip.
- [x] `memory`: nothing there, rubbish, out of range; written and read back.

## Task 2 — the player

- [x] `Video`: `place` (with the covered strip), `show`, `play`, `pause`, `seek`, `volume`; `Said`: `Opened` (length, size), `Ready`, `At`, `Ended`, `Failed`.
- [x] Two ways to open: preview (silent, looping) and page (sound at the level set, once).
- [x] Seeks: only the newest counts, one at a time. Position 30 times a second, only while playing. The display stays on while playing.
- [x] Second try without sound; built anew after a breakdown.
- [x] Samples with a silent sound track. Ignored tests with the real engine, off the screen: what the trial found, plus the breakdown, the released file and no sound device for the preview.

## Task 3 — the stage

- [x] `slider`, round button, buttons without tooltip, icons.
- [x] Video in the clip's own shape, as large as fits, the thumbnail under it until the first picture is there. Click plays and pauses.
- [x] Transport: play, band, clock, speaker, fullscreen. Band: ticks, dimming, handles, playhead; mouse and keys; read aloud as three sliders.
- [x] Speaker: mute, slider below it on hover, with the keyboard and for a second after a key or the wheel.
- [x] "In · Out · selected" with its errors, Export trimmed / Exporting….
- [x] A clip without a length in the library: plays and seeks, no handles, no export. A file that cannot be played: thumbnail, reason, Show in folder.

## Task 4 — the page

- [x] Head row: Clips, "4 / 12", previous, next. Details: day and time, title, table, Favourite, Rename, Show in folder, Delete clip.
- [x] Opening, stepping, leaving; the page goes on with the neighbour of a deleted clip and closes when none is left, when another tab opens and when the recorder stops.
- [x] The question in the panel; the file is let go first; if it could not be deleted the video comes back.
- [x] Rename in place of the title; toasts over the lower end of the panel.
- [x] All keys of the page; Esc does one thing at a time: rename, question, fullscreen, back.

## Task 5 — fullscreen and minimised

- [x] Only the stage, no title bar; the same bar at the lower edge with the volume always there.
- [x] Bar and pointer go after 2 s and come back with the mouse or a key.
- [x] Stepping stays in fullscreen; deleting, leaving and the recorder's end leave it.
- [x] Minimised: paused, goes on afterwards if it was playing.

## Task 6 — proof

- [x] Tests with `TestAppContext` for each line of Tasks 3–5 that a click or a key can reach.
- [x] Pictures at 100, 125 and 150 %, at the smallest size, with the question, a wrong range, the slider, fullscreen, and a file that cannot be played.
- [x] clippy, fmt, all tests, release build, `ui-isolation.ps1`.
- [x] The real window (2026-12-22, step 8): `app-smoke.ps1` with a page section (playing, trim, export, delete through the real recorder), fullscreen with bar and pointer, wheel and click over the video; `measure-window.ps1` with the page.
- [x] README test count, spec §7 and §8, this plan's results, memory.
- [x] What `measure-window.ps1` says: spec §10, "After step 8".
- [x] Report to the user in Turkish, with a short hand test.

## Results (2026-12-20)

Everything the old page does is there. All of it has been tested except in the real window: the user needed the computer, so `app-smoke.ps1 -Mouse` and `measure-window.ps1` wait for their go-ahead (about 8 minutes). Nothing is committed.

### Found on the way

- **Without a sound device the Media Engine waits for ever**, and muting does not help. Found in the trial; see decision 8. The preview of step 4 had the same fault.
- **The speaker could not be reached with Tab.** gpui goes by the `tab_stop` of the focus handle, not by that of the element.
- **A press on the bar in fullscreen also clicked the video below it.** In gpui only `.occlude()` keeps a click from what lies below.
- **Keys did not bring the hidden bar back.** Key listeners run on the way from the focused element to the root, never in its children.
- **Two flaws only the pictures showed:** an end of the trim vanished when the keyboard was on it (gpui fills shadows, so our ring covered it; now it is a border), and at 880×560 a title of three lines cut off the buttons.

### Changed after the user looked at it (2026-12-21)

- **No Trim button in the Clips tab.** It opened the same page as Play.
- **Delete stands beside the other buttons** of the details panel, in one group with Favourite, Rename and Show in folder. Alone at the lower end it looked out of place. The question takes the place of the whole group.

### Checks

| Check | Result |
|---|---|
| Rust tests, whole workspace | 746 passed, 27 ignored (step 4: 661 and 20); 257 of them are those of `trix-window` |
| Frontend tests | 268 passed |
| clippy, fmt, release build | no warnings; `Trix.exe` 12.3 MB, no new crate in it |
| `ui-isolation.ps1` | passed |
| The real Media Engine in a window off the screen | 7 tests: the page knows where the video is (to 2 ms), plays on after a breakdown, plays without a sound device, shows through the lower end, lets go of its file 0.22 s after it is closed |
| Pictures at 100, 125 and 150 %, at the smallest and a large size, in fullscreen | as on the board |
| `app-smoke.ps1 -Mouse`, the real window | **not run yet** |
| `measure-window.ps1` | **not run yet** |

## Hand test for the user

With `target\app\Trix.exe` and their own clips. Deleting is final: record a clip to delete first.

1. Open a clip: it plays with sound. Click on the video, Space, the button: each pauses it and goes on.
2. Drag the playhead, then both blue ends. The left one jumps from second to second, because a clip can only begin there. I and O set them where the playhead is. Export trimmed: a new clip "… (trimmed)" is in the list.
3. Volume: pointer on the speaker, the wheel on it, the Up and Down keys. Close Trix and open it again: the level is the same.
4. Fullscreen: after 2 seconds bar and pointer go, and come back when the mouse moves. Right goes on to the next clip there. Esc leads back.
5. Minimise Trix while a clip plays: it pauses, and goes on when the window is back.
6. Delete clip, with the clip playing: the question stands below, and the page goes on with the next clip.
7. In the list: wheel and double click on a clip that plays in its card.
