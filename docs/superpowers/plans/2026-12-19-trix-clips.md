# Clips — implementation plan

Step 4 of `docs/superpowers/specs/2026-12-18-trix-native-app-design.md` §12. Executed inline, in this order. Nothing is committed until the user asks.

**Goal:** The Clips screen of `Trix.exe` does everything the old grid does: latest clip, grid by day, menus, Select mode with bulk delete, Favourites filter, rename in place, Space preview, all keys of spec §8. Opening a clip shows a placeholder until step 5.

**Architecture:** The rules are plain Rust in `trix-window::model` (`library`, `grid`, `keys`, `time`, `text`, `edit`), without gpui, pipe or clock. An entity `Clips` in `views/clips/` owns them, sends their orders to the recorder on another thread and hands the answers back. Video goes through the new `video` module.

## Constraints

- `trix-window` depends on `trix-client` and `trix-proto`, never on `trix-core`, `trix-daemon` or Tauri (`scripts/ui-isolation.ps1`).
- No `unwrap`, `json!` or panicking index on a path a pipe message or a click reaches (`panic = "abort"`). Zero warnings, clippy included.
- UI text in English, dark only. Colours, sizes and texts from spec §6 and the board `Main`.
- Limits (§10): ≤ 4 M cycles/s visible and minimised, ≤ 100 MB with 200 clips, ≤ 0.5 s until the clips are there.
- The user works on this computer: tests that open a window, take the focus or record the screen are announced and kept for the end. Everything else runs in windows that are never shown.

## Decisions made while planning

1. **A stand-in recorder.** The window talks to the recorder through a small trait, `Link`. Tests and pictures put a made-up recorder behind it, so the whole window can be driven with keys and clicks without a pipe, without a real recorder and without anything on the screen.
2. **Pictures without a window on the screen.** gpui can draw a window that was never shown into a picture with the real Windows renderer (`render_to_image`, feature `test-support`, dev-dependency only). `views/pictures.rs`, an ignored test, writes every state of the screen at 100, 125 and 150 %.
3. **Place of things the board does not show.** `Select` and `Favourites` (instead of "Newest first") stand at the right of the first day heading. The total, "202 clips · 4.3 GB", stands at the end of the list. While the filter is on there is no large area. The Select bar floats at the bottom.
4. **Nothing is ringed until something is selected.** Keys then start from the latest clip.
5. **One Tab stop for the whole grid:** the selected card, then its ⋯. Today Tab walks through every card on screen.
6. **Own virtual list** with known row heights. It keeps its place when the number of columns changes or a clip arrives above, which gpui's `list` does not.
7. **Extra keys, because today's window scrolls with them:** Page Up/Down and Home/End move the selection. The Menu key and Shift+F10 open the menu, as today.
8. **Times follow Windows' region** (13:48 or 1:48 PM).
9. **The preview also stops when the window is no longer the active one.** A looping video behind a game costs frames.
10. **Text field, menu, dialog and toasts are written now**, because rename, menus, delete and errors need them. Steps 5 and 6 use the same ones.

## Files

| | |
|---|---|
| `src/link.rs` | new: `Link`, what the window needs from the recorder's end; implemented for `Supervisor` |
| `src/clock.rs` | new: now with the offset from UTC, 12 or 24 hours |
| `src/model/time.rs` | new: days, "2 min ago", when that changes |
| `src/model/text.rs` | new: lengths, sizes, encoder names, the detail line |
| `src/model/library.rs` | new: loading, events, selection, Select mode, filter, rename, favourite, delete |
| `src/model/grid.rs` | new: rows and heights, arrows, reveal, keeping the place |
| `src/model/keys.rs` | new: which key does what on Clips |
| `src/model/edit.rs` | new: the text inside a text field: selection, words, undo |
| `src/views/{text_field,menu,dialog,toasts,scrollbar}.rs` | new controls |
| `src/views/clips/{mod,screen,latest,card,select_bar,thumbs,preview}.rs` | new: the screen |
| `src/views/clip_page.rs` | placeholder until step 5 |
| `src/views/{controls,theme,icons,shell}.rs` | icon button, tick box, large button; colours and sizes of the board; new icons; `Clips`, toasts and lost focus |
| `src/video/{mod,player,surface}.rs` | new: Media Engine in a child window, first half of §7 |
| `src/views/{pictures,tests}.rs` | tests only |

## Task 1 — rules: time and text

- [x] `time`: `created` with and without offset and broken; Today, Yesterday, "Thursday, 19 November", "19 November 2025"; "just now", "2 min ago", "3 h ago", "yesterday"; when the next change is due, midnight included; leap years.
- [x] `text`: `formatDuration`, `formatBytes` cases from `clips.test.ts`; encoder names of NVIDIA, Intel, AMD and Microsoft; nothing for a missing size, frame rate or encoder.

## Task 2 — rules: the library

Port of `loadClips`, `scheduleClipReload`, `invalidateClips`, `rename`, `setFavorite`, `reveal`, `removeMany`, `setFavoritesOnly`, the `clip_saved`/`config_changed` handlers and of Grid.svelte's Select mode, with every test of `state.svelte.test.ts` that concerns clips, `mergeSaved` and `toggleClipSelection`.

- [x] Pages of 200, restarted if something changes meanwhile (three times at most); an answer of an older load is ignored; "Retry" after an error.
- [x] `clip_saved`: by id, with `removed_ids`, `library_total`, `library_bytes`, and a reload after 100 ms. `config_changed`: another folder starts over; the clip hotkey.
- [x] Deleting one request at a time, with progress; what failed stays ticked; another folder or a lost connection ends it.
- [x] New against today: a removed clip hands the selection to its neighbour also in the middle of a batch; without a selection the latest clip stays the starting point when a new one arrives.

## Task 3 — rules: grid and keys

- [x] Rows with known heights: latest clip, days, cards, footer. Only what is on screen plus one screen's margin is built.
- [x] Arrows: Left/Right ±1; Up/Down the same column of the next row across days, a shorter row gives its last card; clamped. Page and Home/End.
- [x] Reveal with the Select bar's height left free; the place is kept when the width, the columns or the clips change.
- [x] The key table of spec §8, Clips row, with Shift, Ctrl and AltGr.

## Task 4 — the window can be driven without a recorder

- [x] `Link`; `Shell::new` takes it and the stream of notices; `lib.rs` wires the real ones.
- [x] Dev-dependency `gpui` with `test-support`. A first test opens the window with a made-up recorder and reads the pill.
- [x] `views/pictures.rs`: first picture of today's empty window, compared with step 3's.
- [x] The release build does not get any of this: same size of `Trix.exe`, same feature list (`cargo tree -e features`).

## Task 5 — controls

- [x] `edit` + `text_field`: typing, IME, selection with keys and mouse, words, clipboard, undo and redo, Cut/Copy/Paste menu, AltGr.
- [x] `menu`: Up/Down, Enter or Space, Esc, Tab closes; a click elsewhere closes; focus returns; at the pointer or under its button, always inside the window.
- [x] `dialog`: focus stays inside, Esc and a click beside it close it, nothing behind it reacts, the window can still be moved and closed.
- [x] `toasts`: six seconds, as today; read aloud.
- [x] Icon button, tick box, large button; a focused control keeps Enter and Space to itself.

## Task 6 — the screen

- [x] Latest clip, days, cards, footer, scrollbar, as on the board. Thumbnails decoded in the background, at most four at a time, only for what is on screen. All of those are kept, and the last 16 that have scrolled away.
- [x] Mouse: click selects, double-click opens, the play circle and the large picture open, right-click opens the menu at the pointer, Ctrl- and Shift-click start Select mode.
- [x] Keys from Task 3. Focus sits on the selected card, so a screen reader reads title, length and time; keys also work while the focus is on no control.
- [x] Select bar, delete dialog with progress, rename in place, Favourites filter, empty states with the real hotkey, "Loading clips…" after 300 ms, a line with Retry after an error.
- [x] Opening shows the placeholder page; Esc and Back return to the same place.
- [x] Tests with `TestAppContext` for each line above that a click or a key can reach.

## Task 7 — preview

- [x] `video`: Media Engine, muted and looping, in a child window that lets the mouse through, shown with its first frame.
- [x] Space scrolls the card fully into view and starts it; it stops on scroll, another selection, menu, dialog, toast, another tab, another window. Everything it used is released.
- [x] A clip that cannot be played says so in a toast.

## Task 8 — proof

- [x] clippy, fmt, all tests, release builds, all gates; `app-smoke.ps1` with a scratch library; `measure-window.ps1` with 200 clips, where content means "the clips are there".
- [x] Pictures at 100, 125 and 150 % and at the smallest size against the board.
- [x] README test count, `THIRD-PARTY-NOTICES.txt` if a new crate ships, spec where it changed, this plan's results, memory.
- [x] Report to the user in Turkish, with a short hand test.

## Results (2026-12-20)

The Clips screen does everything the old grid does. Opening a clip shows the placeholder page until step 5. Nothing is committed.

### Found on the way

- **The keyboard got lost after a bulk delete**, found by `app-smoke.ps1`: the button that was pressed disappears with Select mode, and a screen reader heard that the keyboard is nowhere. gpui says so while it draws, when no other picture can be asked for. The shell now takes the keyboard back right after that (`cx.defer_in` in `on_focus_lost`).
- **On a large screen the pictures would have been read again and again**, even in a window nobody touches: up to 90 clips fit on 2560x1440, and 72 pictures were kept. Now all that are on the screen are kept, and the last 16 that have scrolled away. After a walk through 200 clips that is 73 MB instead of 92; very fast scrolling costs more for it, 11 M cycles a notch instead of 6.5, because pictures are read again on the way back.
- **The graphics driver gives back the memory of a preview late**: 135 MB while a clip plays, 111 MB 5 s after, 90 MB 25 s after. Twelve previews in a row leave nothing behind, neither memory nor handles.
- The spec's 100 MB are the working set, like the 372–388 MB of the old window. `measure-window.ps1` holds only that against the limit and prints what the process has asked for beside it.

### Checks

| Check | Result |
|---|---|
| Rust tests, whole workspace | 661 passed, 20 ignored (step 3: 525 and 17); 172 of them are those of `trix-window` |
| Frontend tests | 268 passed |
| clippy, fmt, release build | no warnings; `Trix.exe` 12.1 MB, no new crate in it |
| `ui-isolation.ps1` | passed; nothing of `test-support` in the app |
| `app-smoke.ps1`, the real window | 67 checks, 24 of them with a library of clips; a 1.6.1 recorder being replaced among the others |
| The preview in the real window, looked at | the video is there 107–152 ms after Space, round corners, no black picture in 148, gone at once on Esc and when another window comes to the front |
| Pictures at 100, 125 and 150 %, and at the smallest size | as on the board |

The gates that record the screen were not repeated: the recorder did not change in this step.

### Against §10, with 200 clips

| | Limit | Measured |
|---|---|---|
| Start until the clips and their pictures are there | 500 ms | 244 ms |
| Memory just opened, after all clips, after playing | 100 MB | 67, 73, 90 MB |
| Idle, visible | 4 M cycles/s | 1.7 M (1.6 M after playing) |
| Minimised | 4 M cycles/s | 1.6 M |
| A clip plays in the list | 350 M cycles/s | 238 M |

### Worth knowing for the next steps

- Not seen by me: the tray icon (Windows hides it behind the arrow of the taskbar), and the real mouse over a playing video. Both are in the hand test.
- A div registers gpui's own Enter/Space click listener before our `on_key_down`, so `control()` can stop both keys there without losing the click. Cards have to ignore `ClickEvent::Keyboard`.
- A text field must let a key press that types something through: gpui asks Windows for the character only if nobody stopped the key. So the shell's key handler has to skip a focused text field by itself.
- The wheel scrolls three times the scroller's own line height. Setting that on the scroller sets the speed (about 100 px a notch).
- `error` events carry `cmd`. The bar shows a failed `arm`, a toast everything else.
- The recorder sorts clips by id, newest first. Thumbnails keep the video's shape, at most 640 px wide.
- The sample videos of `sample-library.ps1` have no sound. Step 5 needs some that do.

## Hand test for the user

With `target\app\Trix.exe` and their own clips. Deleting is final: record one or two clips to delete first.

1. Wheel, touchpad and scroll bar, also fast down and up again: does it feel smooth, do the pictures come in time?
2. Select a clip, Space: it plays in its card. Turn the wheel over it: it stops and the list scrolls. Space again, and double-click the playing card: the clip's page opens. (One click on it changes nothing.)
3. Right click and the three dots: Favourite, Rename (with Turkish letters), Show in folder, Delete.
4. Select, or Ctrl and Shift with a click: tick several, delete them. The Favourites filter.
5. Press the clip hotkey while the window is open: the new clip comes to the top by itself.
6. The tray icon, behind the arrow of the taskbar, with a dark and a light taskbar.
