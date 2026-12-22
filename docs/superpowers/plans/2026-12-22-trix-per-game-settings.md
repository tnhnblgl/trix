# Per-game settings — implementation plan

Design: `docs/superpowers/specs/2026-12-22-trix-per-game-settings-design.md`. Executed inline, in this order. Nothing is committed until the user asks.

**Goal:** Trix records each game on a list with that game's own settings, from the moment it comes to the front until a while after it was closed, and names its clips after it.

**Architecture:** the recorder owns the list (`games.toml`), looks once a second who is in front, and works out the settings in force: the usual ones with the played game's laid over them. Everything that restarts a recording today goes on doing it, with those settings instead of the saved ones. The window edits the list over the pipe and finds the running programs by itself.

## Constraints

- As in the plans before: `trix-window` never links the recorder; no `unwrap`, `json!` or panicking index on a path a pipe message or a user reaches; zero warnings; English UI; builds at low priority.
- Nothing visible, no recording and no sound on the user's computer. The real window is looked at once, right before the release.
- The recorder must not call into the window-only libraries it loads late (`version.dll` for file descriptions, `dwmapi`).

## Decisions made while planning

1. **`Game` in `trix-proto` is what goes over the pipe and what the file holds.** Its settings are a map from key to value, so "not set" needs no eight options, and the window can hand a row's value on as it does for `config.set`.
2. **The values are checked by laying them over a `Config`** and running the checks `config.set` runs, so there is one set of rules.
3. **Whether a program still runs is asked of the handle opened when it came to the front.** While the handle is open Windows does not give its number to another program.
4. **A restart is asked for only when the settings in force differ before and after**, compared with `recorder::outdated`. So a game that is on the list for its name cannot restart anything.
5. **`restarted` is told only for a change somebody made.** The recorder remembers whether the restart it is waiting for was asked for by a person.
6. **The clip's name goes with the command to the engine**, so the file is right from the first write and the notice in the window shows it.
7. **A game's page uses the rows of Quality and Sound**, reading and writing through two functions that know whether a game's page is open. No second copy of the number fields and sliders.
8. **The window keeps no list of its own of what runs**: it asks when "Add a game" is pressed.

## Files

| | |
|---|---|
| `trix-proto/src/game.rs` | new: `Game`, the eight keys |
| `trix-proto/src/{command,state,message}.rs`, `ClipMeta` | three commands, `game` in the state and in a clip |
| `trix-core/src/games.rs` | new: `games.toml`, read kindly, written whole |
| `trix-core/src/{engine,replay}.rs` | the clip's name comes with the command |
| `trix-daemon/src/games.rs` | new: the list, its rules, who is being played, settings in force |
| `trix-daemon/src/foreground.rs` | new: who is in front (Win32) |
| `trix-daemon/src/{state,recorder,watch,dispatch,run}.rs` | settings in force instead of saved ones; commands; event |
| `trix-window/src/programs.rs` | new: running programs, their names and icons (Win32) |
| `trix-window/src/model/games.rs` | new: rows, words and defaults of a game, without drawing |
| `trix-window/src/model/{preferences,settings}.rs` | the list and its changes in the queue the settings have |
| `trix-window/src/views/settings/games.rs` | new: the section, the list of programs, a game's page |
| `trix-window/src/views/{menu,title_bar}.rs`, `views/clips/details.rs` | pictures and a heading in a menu; the pill; the line "Game" |

## Task 1 — the words both sides use (`trix-proto`)

- [x] `Game` and `GAME_SETTINGS`, with tests of what is on the wire (`path` left out when empty, `settings` always there).
- [x] `games.list`, `games.set`, `games.remove`; `StateReport.game`; `ClipMeta.game`.

## Task 2 — the file, and the clip's name (`trix-core`)

- [x] `games.rs`: what makes no sense in a hand-edited file is left out, the rest counts; an unreadable file is kept aside at the next write; written to a temporary file and renamed.
- [x] `EngineCommand::Clip { reply, game }`, `EngineHandle::clip(game)`; title and `game` in the sidecar. The CLI sends no name.

## Task 3 — the list in the recorder

- [x] Rules: eight keys only, bounds and words as in `config.set`, a bare `.exe` name, a name of 1 to 100 characters in one line, at most 200 games. All or nothing.
- [x] `games.list/set/remove` and `games_changed`; a failed write changes nothing.

## Task 4 — who is being played, and what that changes

- [x] The tracker as a plain function of time, front window and list: starts, desktop and back, two games, ended, back within the wait, wait over, taken off the list.
- [x] Settings in force wherever `lock_config()` feeds a recording: starting, settling, levels, the seconds in `status`.
- [x] `Recorder::settle(…, asked)`; `restarted` only if asked for. `game` in the state, told when it changes.
- [x] Clips and the parts cut out of them carry the game.

## Task 5 — who is in front (`foreground.rs`)

- [x] The front window's program, its inner window for Store apps, the handle kept open; nothing at all with an empty list.
- [x] Tests against the test's own process and a program that is started and ended. What it costs.

## Task 6 — the window's model

- [x] `Preferences`: the list, asked for on connecting, changes in the same queue, refused ones taken back, `games_changed`.
- [x] `model/games.rs`: rows, summary of a game, "Default" words, RAM estimate from the effective values.

## Task 7 — running programs (`programs.rs`)

- [x] Which windows count, one entry per program, the name to show, the icon. Behind a trait, with a stand-in for the tests.

## Task 8 — the section and the list of programs

- [x] Menu with a heading, pictures, second lines; "Choose its file…". Section "Games" between Quality and Clips. Adding, opening, keyboard, screen reader.

## Task 9 — a game's page

- [x] The eight rows, dimmed while they follow the usual settings, Reset; rename; remove; leaving the page in every way there is.

## Task 10 — the pill and the clip's details

- [x] "Ready · name", cut off when long; the line "Game".

## Task 11 — proof

- [x] All quiet checks; pictures looked at; the window on the real recorder; idle cost of the recorder against before.
- [x] README, `docs/ship/README.txt`, both specs, this plan.
- [x] `app-smoke.ps1` has a scenario "A game with settings of its own", for the one run with the real window before the release. **Not run yet**: it opens a window, and that has to be asked for.

Results, 2026-12-22, with the final program: 999 Rust tests (912 before this step) and 268 of the frontend passed, no warning; `ui-isolation.ps1`; `update-rehearsal.ps1` (63 checks); the window on the real recorder (3 passed, one of them new: the recorder names the program that is in front on this PC); the pictures of every screen, those of the games against the approved drafts.

The recorder while it records nothing, 10 s each, one after the other:

| | Memory | Modules | Cycles per second |
|---|---|---|---|
| 1.6.1 | 13.7 MB | 38 | 1.4 M |
| No games on the list | 13.8 MB | 38 | 2.0 M |
| 20 games nobody plays | 13.9 MB | 38 | 2.2 M |
| One of them in front | 13.9 MB | 38 | 2.0 M |

Of that, a look at who is in front takes less than 0.2 M: a two-hundredth of a percent of one core.

What building it showed, and is in the design now:

| Found | Now |
|---|---|
| Games change the resolution right when they come to the front, which is exactly when Trix starts anew for them. For that moment there can be no screen to record, and Trix would have said "Not recording". | It is tried again every second, and told only after five |
| The recorder asked for two rights to look at a program: its name, and to wait for its end. | It asks for the first only, the least there is, and looks at the exit code. On this PC every program can be looked at that Windows itself does not protect, elevated ones too |
| A program's description is often no name: it is the file's name again, or the tool the game was made with. | Then the window's title counts |
| A program states itself how long its description is. | Nothing is read past the block Windows has handed out, whatever it says |
| Looking at a number on a game's page and leaving it would have made it the game's own. | A value that is the one already shown changes nothing |
