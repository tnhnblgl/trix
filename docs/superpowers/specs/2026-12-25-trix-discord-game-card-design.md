# The game on the Discord card — design

**Status: approved by the user, 2026-12-25** (a sample card on their own profile, and two questions). Builds on `docs/notes/2026-08-22-discord-rich-presence.md`. Built and tried by the user the same day, released in 2.1.0. §7 changes some of it, of 2027-01-01.

## 1. Goal

Until now the card said "Clipping with Trix" whatever was running. Medal's says which game. The user wants the same: **"Clipping {game} with Trix", with the game's logo beside it.**

## 2. What the user gets

- While a game is played the card says "Clipping Counter-Strike 2 with Trix". The large picture is the game's logo, Trix's own is small in its corner. The clock counts from when the game was first in front.
- It stays while the user looks at something on the desktop, and goes back to "Clipping with Trix" when the game is closed. With two games running, the one in front counts.
- **Every game Discord knows is named by itself**: 9,926 of them. A program that is no game never is.
- **A game on the user's own list (Settings → Games) has the name they gave it**, as on its clips. If Discord does not know it, the logo stays Trix's.
- One switch as before, "Discord presence", on by default. There is no second one for the name: whoever does not want the game shown switches the card off.

**Limits:**

- The list comes with Trix. A game that comes out later is unknown until the next release, unless the user adds it to their games.
- Discord shows the game itself as well, as "Playing …", because it looks for games on its own. Medal's card stands beside that in the same way.
- A change can take up to 15 seconds to show, see §5.

## 3. Whether Discord allows it

The note of 2026-08-22 said that Discord ignores a `name` in the activity. It did until 2025. Discord then allowed it for its Social SDK (change log of 2025-10-15), and says nothing about the pipe Trix uses. So it was tried out on the user's Discord on 2026-12-25, with their consent, for one minute:

- The answer to `SET_ACTIVITY` had `"name": "Clipping VALORANT with Trix"`, as it was sent.
- `large_image` was an address, `https://cdn.discordapp.com/app-icons/700136079562375258/….png?size=512`. It came back as `mp:external/…`, and Discord's own copy at `media.discordapp.net` loads.
- `small_image: "logo"` was found among the application's pictures.

If Discord ever stops taking a `name`, the application's own takes its place, and the card is what it was in 2.0.

## 4. Which program is which game

`crates/trix-daemon/assets/games.txt`, made by `examples/make-games-list.rs` from the list Discord gives to everybody (`https://discord.com/api/v9/applications/detectable`, 25,894 entries, 13.5 MB). One line per program:

```text
cs2.exe<TAB>win64<TAB>Counter-Strike 2<TAB>1158877933042143272/558f5a26ecb3b17c3dea3d15c1df537a
```

- **It is part of Trix.** Fetching it would be a third reason for Trix to speak to the internet, and 13.5 MB to read. It makes `Trix.exe` 1.1 MB larger and the download about 0.5 MB. **Make it anew before each release**; the command stands at the top of the example.
- It is sorted by the file and searched where it lies (`known.rs`), so it costs no memory.
- The folders decide between programs of the same name: 195 games have a `game.exe`. The longest match wins.
- Programs that run many games (`javaw.exe`, `hl.exe`) are told by how the title of their window begins. Only for these is Windows asked for the title. It is compared and forgotten.
- A few much-played games are added by hand because Discord's list has no program for them, among them Team Fortress 2, Counter-Strike 1.6, FiveM and Point Blank.
- **Left out:** 47 tools that are on Discord's list, like RPG Maker and Lossless Scaling.

## 5. When the card changes

`presence.rs`, in the thread that is there anyway:

- Once a second, and only while Discord is connected, it asks which program is in front, as the per-game settings do (`foreground.rs`: one right, nothing read from the game).
- Discord takes about one change in 15 seconds, so the next one waits until then. The first card of a connection already has the game.
- Discord counts the name in UTF-16, at most 128, and refuses the whole card for one text that is too long, or for a text on a picture that has only one letter. Names are cut to fit.
- If a card is refused all the same, Discord goes on showing the one before it, and the log says why.
- The name of a game is never logged.

## 6. What it says about privacy

The card now tells whoever sees the user's profile which game they play. Trix sends that to the Discord app on the same PC and to nobody else; Discord fetches the logo. The Settings row and `README.md` ("Privacy") say so.

## 7. Games by their number on Steam (2027-01-01)

**Why.** Medal named ROB RUN and Trix did not. Discord's list has had the game since 2026-11-01, but only with its number on Steam and without a program, and the generator left such entries out. That is how new games arrive: between the lists of 2026-12-25 and 2027-01-01 not one Windows program was added. Of the 100 most played games on Steam, Trix knew 83.

**What changed**, in the order in which the card looks (`Daemon::named`):

1. **The number.** Steam writes `steamapps\appmanifest_<number>.acf` beside the folder of each game, with its number, name and folder. So the path of the program in front says which game it is (`trix-daemon/src/steam.rs`), and `assets/steam.txt` has the logo for 20,973 numbers. The name is the one in Steam's file. If two games share a folder, like Half-Life and Counter-Strike, the number says nothing. Number 1938090 is not on the list either: it is all of Call of Duty since Modern Warfare II, and there the program says more.
2. **The program**, as in §4.
3. **Steam itself**, for a game that is on neither list. Approved by the user on 2027-01-01 as a third reason to speak to the internet. `Trix.exe --share` asks the store's public interface about the number, without an account and with nothing about the user in it; the recorder still has no HTTP client. The answer is kept in `steam.toml` beside the settings. Nobody asks while the card is off or Discord is not running.

With both, Trix knows more than 20,000 games by itself, and 95 of those 100. The other five are three programs, and a demo and Football Manager 27, which step 3 names.

**What is no game.** Discord's list has programs on it without saying so. Steam's `type` tells them apart, and films, music and tools with them. A program is named only if the user has put it on their own list.

**What it costs.** `Trix.exe` is 1.3 MB larger, the download about 0.7 MB. To look up a program takes 1 to 2 ms, once each time another one comes to the front.

**Make both lists anew before each release:** `scripts\games-list.ps1`, about two minutes. It asks Discord for its list and Steam what each number on it is.

**What is left.** A game that is new and not on Steam is unknown until the next release, unless the user adds it. Steam's own catalogue on the disk (`appcache`) would have the same answers without asking, but its format changes and nobody documents it.
