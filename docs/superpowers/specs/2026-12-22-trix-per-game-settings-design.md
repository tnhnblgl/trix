# Per-game settings — design

**Status: approved by the user, 2026-12-22** (drafts of the two screens and a description of how it behaves). Outline: §14 of `2026-12-18-trix-native-app-design.md`. Ships in 2.0.

Drafts (private canvas): https://claude.ai/artifact/XSv5S25YW4qPGKhVHQTrjS, page "Oyunlar", boards `Games` and `Game`.

## 1. Goal

One set of recording settings does not fit every game. A fast shooter deserves 120 frames a second and a loud microphone; an exclusive-fullscreen game may only record with Desktop Duplication; a heavy game may need a smaller buffer. Today the user changes Settings before every game and back afterwards. Trix should do that by itself.

## 2. What the user gets

- **Settings → Games** lists the games Trix knows. "Add a game" shows the programs running now, or takes a file.
- **A game's page** has eight rows: replay buffer, frame rate, target bitrate, peak bitrate, rate control, capture method, PC sound, microphone. A row left alone follows the usual settings and says "Default". A changed row counts for that game only; "Reset" gives it back. The RAM estimate shows what this game will need.
- **When the game comes to the front** its settings are in force a moment later, and the title bar says "Ready · Counter-Strike 2". Switching to the desktop and back changes nothing. Between two such games, the one in front wins.
- **When the game is closed**, Trix waits as long as the buffer is before the usual settings come back, so its last moment can still be clipped.
- **Clips are named after the game.** A game can be on the list for its name alone.

**Limits the user was told:**

- New settings mean a new recording, and that empties the buffer: when the game comes to the front, and whenever the user switches between two running games that both have settings of their own.
- A game is known by its program. Java Minecraft is `javaw.exe`, as every other Java program is.
- "PC sound" is the sound of the whole PC. Recording only the game's own sound is a bigger, separate feature.

## 3. The list

`%APPDATA%\trix\games.toml`, beside `config.toml`, written by the recorder only:

```toml
[[games]]
exe = "cs2.exe"
name = "Counter-Strike 2"
path = 'D:\Steam\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe'

[games.settings]
fps = 120
mic_volume = 140
```

- **A file of its own.** `config.toml` refuses keys it does not know, and a refusal costs every setting in it. Somebody who goes back to 1.x would lose them all.
- `exe` is the file's name, compared without regard to upper and lower case. There is one game per `exe`. `path` is only there for the icon; a game that moved to another drive is still found.
- `settings` holds only what is the game's own: any of `replay_seconds`, `fps`, `bitrate_kbps`, `max_bitrate_kbps`, `rate_control`, `capture_method`, `system_volume`, `mic_volume`. Everything else (microphone, monitor, shortcuts, folders) stays one for all games.
- A value follows the rules `config.set` has. `games.set` takes a game as a whole or refuses it as a whole. A file somebody edited by hand is read kindly: what makes no sense is left out with a line in the log, the rest counts.
- At most 200 games, names up to 100 characters: the whole list stays far below the pipe's limit for a line.

## 4. Which game is being played

The recorder looks once a second, in the thread that wakes once a second anyway, at which program the front window belongs to. (The outline had a `SetWinEventHook`. It would need a thread with a message loop, tells of every window change on the PC, and the few milliseconds it saves are lost in the second the settings take to settle.)

- `GetForegroundWindow`, then its process id. Only when that id changes is the process opened, with `PROCESS_QUERY_LIMITED_INFORMATION` and nothing else, and asked for the name of its file; later, whether it still runs (`GetExitCodeProcess`). It is the least right there is, and Task Manager needs it too; elevated programs grant it to one that is not. Nothing is read from the game's memory and nothing is loaded into it. A program that refuses counts as not on the list.
- The front window of a Store app belongs to `ApplicationFrameHost.exe`; the program is the one its inner window belongs to.
- With an empty list there is nothing to look for, and Trix does not look. A program that is not on the list is neither logged nor kept.

**Being played** starts when a program on the list is in front. It ends when that program has ended and as many seconds have passed as the buffer holds. If the same game is in front again before that, nothing has happened; games that start themselves anew to change their resolution do this. Another program on the list in front takes over at once. Taken off the list, a game is no longer being played.

This goes on whether or not Trix records. A game never starts a recording.

## 5. Settings in force

The usual settings with the played game's own values laid over them. Everything that records asks for these; `config.get` and the Settings screen go on showing the usual ones.

- If the settings in force change in something a running recording cannot take up, it is started anew after a second of quiet, as for any other setting. A game with only a name, or whose values are the usual ones, restarts nothing. Levels count at once, except to and from 0.
- The window says "Recording restarted, so the last seconds were cleared." only if somebody changed a setting. A game coming to the front is announced by the pill, not by a notice.
- Games change the resolution right when they come to the front, which is when Trix starts anew for them, and for that moment there may be no screen to record. Such a start is tried again every second, and only after five seconds does anybody hear of it: the patience a lost screen gets as well.
- A usual setting the played game overrides restarts nothing when it is changed.

## 6. On the pipe

| | |
|---|---|
| `games.list` | `{"games": [game, …]}` |
| `games.set` `{"game": game}` | adds it, or replaces the one with the same `exe`; answers with the game |
| `games.remove` `{"exe": "cs2.exe"}` | takes it off the list |
| event `games_changed` | the whole list, after every change |
| `status`, event `state_changed` | gain `game`: the name of the game being played, or `null` |
| clips | gain `game`, if they are of one |

A game is `{"exe", "name", "path"?, "settings": {…}}`.

A clip saved while a game is being played has the game's name as its title and in `game`; renaming changes only the title. A part cut out of a clip keeps `game`. Screenshots and the CLI stay as they are.

## 7. The window

- **The programs running now** are found by the window itself; the recorder has nothing to do with it. Shown: every program with a visible window that has a title, except tool windows, hidden Store windows, Explorer and Trix; each program once, the one in front first. Its name comes from the file's description, unless that is empty or says nothing about the game ("OpenJDK Platform binary", an engine's name); then the window's title is used, then the file's name. The user can rename it.
- **Icons** come from the program's own resources, read away from the thread that draws and freed when Settings is left. A program without one gets its first letter, once that is known.
- After adding, the game's page opens. Adding a game that is on the list opens its page; only where it is stored is noted anew.
- A value that is the one already shown is not the game's own: who looks at a number and leaves it changes nothing.
- Removing asks nothing: it is two clicks to have the game back, and no clip is touched.
- A click on a section or on the tab "Settings", Escape, Backspace and "‹ Games" leave the page. Looking at another tab in between does not.
- The pill carries the name only while Trix records. A long name is cut off with "…".
- The details of a clip have a line "Game".

## 8. When something goes wrong

- The list cannot be written: the change is refused with the reason and the list stays as it was, in the window too.
- The file cannot be read: Trix records with the usual settings and logs why. The unreadable file is kept beside the new one when the list is next written.
- A game's settings make recording impossible (Desktop Duplication on a computer without it): Trix says "Not recording" and why, as today, and tries again. Changing the setting on the game's page tries at once.

## 9. Testing

- The rules of §3 to §5 as plain functions and against the recorder without a screen, with made-up times and a made-up front window.
- The real question to Windows against the test's own process and a program the test starts.
- The window against the stand-in recorder; drawings of both screens; the window against the real recorder with a list in a folder of its own.
- What the recorder costs while idle, before and after.
- One real game, by hand.

## 10. Not in it

The game's own sound, a different microphone, folder or shortcut per game, games recognised by title or folder, starting to record because a game starts, sorting or filtering clips by game.
