# Proof — implementation plan

Step 8 of `docs/superpowers/specs/2026-12-18-trix-native-app-design.md` §12. Executed inline. Nothing is committed until the user asks.

**Goal:** know, and not believe, that the new Trix does everything the old one does (every screen, every key of §8) within the limits of §10.

**Order:** first what needs nobody's screen. Everything that does runs once, at the very end, in one go (`scripts/window-gates.ps1`), because the user works on this computer and has put it off three times.

## Task 1 — screen by screen

- [x] Every file of `crates/trix-ui/web/src` read again and compared with `trix-window`, function by function.

**No feature is missing.** Two texts differed and follow the old window again:

| | was | is |
|---|---|---|
| Select mode, while the filter is on | "Select all" | "Select all favourites" |
| Total time of a clip in its controls | "0:12" | "0:12.4", with tenths like the time beside it |

What is different on purpose:

| Old window | New window | Decided in |
|---|---|---|
| Buffer seconds and meter in the title bar | the pill says Ready, Paused or why not | spec §4 |
| Arm and "Re-arm" notice | ready as soon as it opens; a setting that needs a new recording applies after a second | spec §4 |
| Count and size of the library above the list | at its end | boards |
| Trim button on a card | none: the page opens with one click and trims | user, 2026-12-21 |
| Delete question as a dialog on the clip page | in the details panel, beside the video | user, 2026-12-20 |
| Title with Save and Cancel | in its place: Enter or leaving it saves, Esc cancels | boards |
| `i` sets In exactly at the playhead | at the keyframe before it, where the recorder will cut | spec §8 |
| A screenshot opens with the second click | with the first; Copy and the menu are on the card | plan of step 6 |
| Buttons to save a hotkey | saved as soon as it is pressed | plan of step 6 |
| Fullscreen controls always there | gone after two seconds without the pointer | user, 2026-12-20 |
| Volume slider beside the speaker | below it, while the pointer or the keyboard is there | boards |
| "Stats interval" in the settings | left out; still read from `config.toml` | spec §4 |
| Version in the menu on the left and in the settings | in the settings | boards |

A setting the recorder knows and the window does not show fails `every_setting_has_its_row`.

## Task 2 — key by key

- [x] Every row of §8 has a test that presses the key in the real view (`views/*/tests.rs`), on top of the rules in `model/keys.rs`. No row without one.
- [x] The same once more sentence by sentence, because a row can have a test and still promise more than it presses. Five promises were kept by the code and by no test; they have one now: Tab goes through the settings **from top to bottom**, Tab stays **between the two answers** of a question, Up and Space in a menu and End, Home and Tab in a list, all keys of a **slider in the settings**, and Shift+Space in Select mode.

| §8 | Tests |
|---|---|
| Clips | `arrows_walk_through_the_clips_and_the_list_follows`, `space_plays_the_selected_clip_where_it_is`, `the_keys_of_select_mode`, `ctrl_and_shift_tick_clips`, `the_menu_listens_to_keys`, `deleting_asks_first`, `esc_leads_back_to_where_the_list_was_left`, `one_click_selects_a_clip_and_two_open_it`, `a_click_beside_the_clips_takes_the_mark_away` |
| Clip page | `the_keys_of_the_page`, `space_the_video_and_the_button_pause_it`, `arrows_and_buttons_lead_to_the_clips_beside`, `whoever_hurries_past_clips_opens_none_of_them`, `up_and_down_change_the_volume`, `the_ends_are_set_at_the_playhead_and_saved`, `the_wheel_changes_the_volume_on_the_speaker_only` |
| Trim handles, playhead | `the_playhead_and_both_ends_listen_to_keys`, `a_handle_leaves_the_other_keys_to_the_page` |
| Shots | `the_keys_go_from_one_to_the_next`, `one_click_shows_it_large_and_esc_leads_back`, `screenshots_know_fewer_keys_than_clips` |
| Rename | `esc_leaves_the_title_as_it_was_and_everything_else_saves_it`, `a_clip_is_renamed_in_its_place` |
| Dialogs, menus, selects | `deleting_asks_first` (clips and shots), `the_menu_listens_to_keys`, `a_list_offers_what_there_is` |
| Sliders, steppers | `a_slider_takes_all_arrows`, `the_keys_move_a_slider`, `a_number_goes_up_and_down`, `a_number_can_be_typed` |
| Settings | `a_hotkey_is_pressed_and_saved`, `tab_brings_every_control_into_sight`, `keys_move_the_page` |
| AltGr is not Ctrl | `nothing_is_exported_by_typing_a_euro_sign` |
| Screen readers | `a_screen_reader_can_press_what_it_reads`: every control of every screen has a role and a name nothing else on it has, and answers |

## Task 3 — what the last run needs

Found while reading the gates once more, since they get one chance:

- [x] **They would have cleared away what belongs to the installed Trix.** Five seconds after its window opens, Trix deletes what 1.x left in `%LOCALAPPDATA%`. `target\app` did not look like a place where cargo builds, so trying out the new Trix, by hand or in a gate, would have cost the user's 1.6.1 its browser data. `build-app.ps1` leaves a `.cargo-lock` there now, and the gates refuse to open a window without one.
- [x] The last two rows of §10 were in no gate. `recorder-cost.ps1 -Check` holds recording against them, and `window-gates.ps1` runs it on both graphics cards. That includes the measurement on Intel that was put off on 2026-12-19. If one is over, it measures 1.6.1 as well: a new graphics driver may need more for both.
- [x] `recorder-cost.ps1 -Gpu` with a window: `Trix.exe` is one program now, so the window has to come from the same copy, or it would send the recorder under test away.
- [x] A test of the recorder failed once in some hundred runs: it wanted two screenshots within one second and went by the real clock. It has a fixed time now.
- [x] **An update could fail because somebody was reading the program.** The rehearsal did, once: it looked at `trix-ui.exe` in the very moment Trix wanted to replace it, and Windows refuses that. Virus scanners read every new program in the same moment. `update::rename` tries again for up to two seconds now, for 2.x's own updates and for the stand-in of `trix-ui.exe`. The updater of 1.x cannot be changed: there such an update fails, puts everything back and can be tried again. The rehearsal waits until Trix is done before it looks.

## Task 4 — the quiet checks, with the final program

- [x] All tests, clippy, formatting, `ui-isolation.ps1`, the pictures of every screen. No warning. Once more after the repairs of Task 5: 912 Rust tests and 268 of the frontend passed.
- [x] `build-app.ps1` (13.5 MB), `trix-cli`, `update-rehearsal.ps1` with the code of 1.6.1 and 1.3.0 (63 checks passed), the window on the real recorder (`with_recorder`, 2 passed).

## Task 5 — the real window, after asking, once

- [x] `scripts/window-gates.ps1 -OldTrix <folder of 1.6.1>`: about a quarter of an hour in which nobody may touch the computer.
- [x] Repair what it finds; `-Only` repeats single gates, `app-smoke.ps1 -Only` single scenarios.
- [x] Spec §10, "After step 8". Close the open boxes of the plans of steps 5, 6 and 7.
- [x] README, memory, a report in Turkish with a short hand test.

Run on 2026-12-22 from 18:08 to 18:20, what had failed repeated from 18:31 to 18:46. All of it passes. The numbers are in spec §10.

What it found in Trix, and no test without a window had:

| Found | Now |
|---|---|
| Four texts said nothing to a screen reader: "Clip 2 of 21", what is selected, the clips folder, the sound file. Windows takes the name of plain text from its value, and they had a label. | `read_out` in `controls.rs`; a test of all screens looks for such text |
| A screen reader could raise and lower a number, but not set one. | It can |
| The pictures of a tab stayed in memory after it was left: 104–116 MB at the end of a tour, where 100 is the limit. | Only those seen last stay: 98 MB at most |
| A minimised window kept its paused video, and with it more than 40 MB and a thread of the graphics driver. | The video is taken off, and is back 0.18 s after the window |
| The recorder held 2 MB of libraries that only the window needs. | They are loaded when they are called |

What it found in the gates themselves: a function that was unknown in the next scenario, an empty list that was counted, keys sent before the field that wants them listened, an event read before it could arrive, memory read before the graphics driver had given it back, and a fixed limit for something that differs by 3 MB from run to run.

**Not checked there:** copying a screenshot and the diagnostic info, because the clipboard held something the gate could not have put back. It is in the hand test.
