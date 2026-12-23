# Sharing clips to Discord — design

**Status: approved by the user, 2026-12-23; built and tried by them with the real Discord on the same day.** Outline: §15 of `2026-12-18-trix-native-app-design.md`. Plan: `docs/superpowers/plans/2026-12-23-trix-discord-sharing.md`. Ships in 2.0.

Drafts (private canvas): https://claude.ai/artifact/XSv5S25YW4qPGKhVHQTrjS, page "Discord'a gönderme", boards `Share`, `ShareTrim`, `ShareSettings` and `ShareStates`.

## 1. Goal

A good clip is made to be shown to friends. Today that means finding the file, dragging it into Discord, and being told that it is too large. Trix should send it with one button, and help when it does not fit.

**Decided by the user:**

- Discord first, through a webhook. Nothing is sent by itself; only the Share button on a clip sends.
- When a clip is larger than the server takes, both ways are offered, and the choice is made after Share was pressed: shrink it, or trim it.
- The limit depends on the server's boost level: 20 MiB for a server without one, 50 MiB at level 2, 100 MiB at level 3. Level 1 does not raise it, so it counts as none.
- A post can be deleted from Trix. The webhook's address is treated like a password.
- Copy link gives the link of the video itself, not of the message. Open uses Discord's own protocol, so the post opens in the Discord app.

## 2. What is known

Measured on the user's PC on 2026-12-23, on temporary copies:

- 206 clips, all 1920×1200 at 60 fps, 22 s at most. 60 are larger than 20 MiB; at 50 MiB all fit. Of those 60, half the bitrate is left at worst and three quarters for most, so shrinking them does not need a smaller picture.
- Windows' own hardware pipeline made the largest one (20.9 s, 36.2 MB) into 19.3 MB in 2.9 s. With 10 MiB as the limit, two clips came out 1 and 7 % above it. Two of the five attempts hung without a word; why was not looked into.
- An ordinary program on this PC reaches `discord.com`. Many cannot: Discord is blocked in Turkey as of December 2026. The message for that has to be plain.

A webhook does not tell its server's boost level, nor the names of the server and the channel. Only its own name is known.

## 3. What the user gets

**Share** is the first button on a clip's page, and in the menu of a clip in the list. It opens a card in the details panel, where the delete question is too:

| When | The card |
|---|---|
| No channel yet | "Send clips to Discord": **Set it up** goes to Settings → Sharing |
| The clip fits | "Send to Discord?" with its size and the webhook's name: **Send** |
| It does not | "Too large for this server": **Shrink to fit**, **Trim it** |
| On its way | A bar with "12.1 of 19.3 MB", or what is done before that: **Cancel** |
| Sent | "On Discord", when and how large: **Copy link**, **Open**, **Delete post** |
| It failed | "Not sent", and why: **Try again** |

A clip that fits is asked about as well. One click too many must not show somebody's screen to a whole server. The question keeps the keyboard until it is answered; Esc and a click elsewhere mean Cancel.

With Share there are five buttons in the panel. They are a little narrower than elsewhere, so that they still take two rows and Delete does not stand alone. "Favourite" keeps its word when it is on, and only its star is filled: "Favourited" would send the buttons behind it to other places.

**Shrink to fit** says beforehand what will become of the clip: "Stays 1920×1200 at 60 fps, a little softer", or "Becomes 1152×720 at 60 fps". The clip in the library stays as it is.

**Trim it** uses the trim band that is there already. The last part that fits is selected from the start, because the hotkey is pressed after the moment. Beside the times stands how large the part is and whether it fits. "Send this part" takes the place of "Export trimmed" until it is sent or cancelled. Nothing is added to the library.

**Copy link** copies the link of the video itself. Anybody can watch it in a browser, without being in that server. Such a link ends after a day, and the time is written in it; in a message on Discord it is renewed by Discord. Trix therefore gets a new one each time the button is pressed, and says how long it lasts: "Link copied. Anyone can open it until tomorrow at 21:20." The link of the message would never end, but only members of the server can open it; Discord itself offers it, one click after Open.

**Closing the window** does not stop it. Several clips are sent one after the other; each goes to the channel its card has named, also if another one was set meanwhile. Removing the channel calls all of them off. If something fails while no window is open, the next one says so. Quit in the tray says "Quit and stop sending" for as long as something is on its way.

**The message** in the channel is the video, with the clip's name if the user gave it one, and the game's name if known. A name like `clip_20261222_211405` is left out. Nobody is mentioned, whatever the name says.

**Settings → Sharing**, a section of its own between Clips and Trix:

- *Discord channel*: a field for the address and how to get one. Trix asks Discord whether it is valid, then shows only the webhook's name, with "Change…" and "Remove". The field stays open while another window is in front: the address is being fetched from Discord then. Enter, "Connect" or a click elsewhere in Trix ends it.
- *Server boost level*: None, 2, 3. The text beside it says that level 1 is the same as None.

## 4. A program of its own for it

`Trix.exe --share`, a third role beside the window and the recorder. The recorder starts it for one job, and it ends with that.

- **Not in the recorder**: it decodes and encodes with the graphics driver, which sometimes hangs, and speaks to the internet. Neither may ever stop a recording or stay in its memory. The recorder has no network code, and that stays so.
- **Not in the window**: whoever has pressed Send goes back to the game.
- **The big cores are for the game.** The recorder keeps it on the small ones (`speed.rs`), and on the graphics card it has the recorder's low priority. On the small cores it takes a quarter longer: 7.7 s instead of 6.3 on the Intel card and 3.5 s instead of 2.7 on the NVIDIA one, for 21 seconds of 1920×1200 at 60 fps. On the processor its priority stays the usual one: with a lower one it never came to an end beside a game that took all of four cores. With the usual one it took 39 s and 18 s there, and that game kept 99.7 % of them.

The job comes as one line of JSON on its input, because a command line can be read by every program. It reports on its output, a line for each step. Its input stays open: when that ends, the recorder is gone, and it goes too. The recorder ends it on Cancel, on Quit, and when nothing was heard of it for 30 s; where it has to wait longer it says so first. It works in `%TEMP%\Trix-share`, which the recorder empties after every job and when it starts.

**Only this program can read the address.** It checks a new one, has Windows encrypt it and hands the sealed form back. The recorder keeps that and gives it to the next one. So the plain address passes through the recorder once, on its way from the window, and nothing in the recorder could decrypt it afterwards.

## 5. Shrinking (`trix-core/src/shrink.rs`)

The graphics card decodes the clip and scales it if need be, the recorder's own encoder encodes it anew, the sound is copied as it is. Where there are two cards it is the one that needs less power, because a game runs on the other.

What that costs somebody who plays meanwhile, measured with a made-up game that takes all a card has: on the other card 1 to 3 % of its pictures, on the same one 10 to 20 %, for as long as the shrinking takes. A recording beside it lost none, with and without that game (`shrink/while_recording.rs`).

- What the video may have: 96 % of the limit, divided by the length, less the sound.
- The picture stays as it is while that is at least 0.035 bits for each pixel (4.8 Mbit/s at 1920×1200 and 60 fps). Otherwise it becomes as high as 1080, 720 or 540 lines allow. The number comes from comparing every picture with the original's, for two fast clips on both graphics cards: at 4 Mbit/s the own size was still a little closer to it than any smaller one, at 2.5 Mbit/s all smaller ones were closer.
- Below 1 Mbit/s nothing good can come of it, however small the picture. Then only trimming is offered.
- For 1920×1200 at 60 fps and 20 MiB that makes: its own size up to 32 s, 1080 lines up to 39 s, 720 up to 1:23, 540 up to 2:15.
- The finished file is measured. If it is too large, it is made again with as much less as it was too large, three times at most.

## 6. How large a part is

`library.keyframes` answers with one list more: how many bytes of the file come before each keyframe. Between two, what is missing is estimated in proportion; what is said beforehand was at most 0.02 % off. A part fits up to a twentieth of a MiB below the limit, so that nothing that reads "20.0 MB" is said to fit into 20 MB, and what reads "19.9 MB" does. The cut file is measured before it is sent.

## 7. Discord (`trix-share`, a new crate)

| What | How |
|---|---|
| Is the address valid? | `GET /webhooks/{id}/{token}`: its name, server and channel ids |
| Send | `POST /webhooks/{id}/{token}?wait=true`, multipart: `payload_json` with `allowed_mentions: {"parse": []}`, and the file |
| A link to the video | `GET /webhooks/{id}/{token}/messages/{message}`: the `url` of its attachment, with a signature that is still good; `ex` in it says until when |
| Delete | `DELETE /webhooks/{id}/{token}/messages/{message}`; "unknown message" counts as deleted |

- Of an address only the id, the token and a `thread_id` are kept. Trix always speaks to `https://discord.com/api/v10`, whatever host was pasted, and follows no redirects.
- Discord wants every program to name itself and its address: `DiscordBot (https://github.com/tnhnblgl/trix, 2.0.0)`, the address the updater uses. Nothing about the user is sent.
- Too many requests (429): wait as long as Discord says, then again. Server errors: twice more. If the connection breaks after the whole file has gone out, Trix does not try again by itself, or it might be there twice; it says that the channel should be looked at.
- A forum channel wants a title for the post (220001): sent again with the clip's name, and remembered.
- "Open" is `discord://-/channels/{server}/{channel}/{message}`: the server is known from the check of the address, the other two from Discord's answer to the upload. On a PC without the Discord app nothing would happen, so there the same place is opened in the browser, at `https://discord.com/channels/…`.

| Discord says | Trix says |
|---|---|
| No answer, connection refused or cut | Discord can't be reached from this connection. |
| 401, 404, 10015, 50027 | This channel's address no longer works. Make a new one in Discord, then set it in Settings. |
| 413, 40005, 50045 | Discord finds it too large. Check the boost level in Settings. |
| 400001 | This server does not take files right now. Try again later. |
| 429, for longer than Trix waits | Discord wants a pause of 3 minutes. Try again then. |
| Server errors, three times | Discord has trouble of its own right now. Try again later. |
| Nothing more, after all of the file went out (504 too) | The connection broke at the very end. Look in the channel first: the clip may be there already. |
| 10008, when a link is wanted | This post is no longer on Discord. The clip can be shared again. |
| Anything else | Discord refused it, with its words. |

Where a message does not say what to do, the card adds "Your clip is still here."

## 8. What is kept

- `%APPDATA%\trix\share.toml`: the address, encrypted by Windows for this account (`CryptProtectData`), the webhook's name and ids, the boost level. A file of its own, because a 1.x that somebody goes back to refuses all settings over one it does not know.
- In the clip's own metadata: `shared`, with the ids of the webhook, server, channel and message, whether that is a thread, when, and how large. 1.x ignores it. A post can only be deleted, and its link only be asked for, with the webhook that made it; after a change of channel Trix says so. The link of the video is not kept.
- The address is never in a log, an answer of the recorder, the diagnostics or an error text. The window gets the name and nothing else; the diagnostics say whether there is a channel, and the boost level.
- Deleting a clip leaves its post, and the delete question says that.

## 9. On the pipe

| Command | |
|---|---|
| `share.get` | the state: whether there is a channel, its name, the boost level, the limit in bytes, and every clip on its way with how far it is |
| `share.connect {address}` | asks Discord first; the old one stays if the new one is not valid |
| `share.disconnect`, `share.set {boost_level}` | |
| `share.send {clip_id, shrink, start_ms?, end_ms?}` | answers at once; the rest comes as events |
| `share.cancel {clip_id}` | calls it off, or takes away the message that it failed |
| `share.link {clip_id}` | asks Discord, answers with the link and when it ends |
| `share.delete {clip_id}` | answers with the clip as it is then |

All but the last two answer with the whole state, and so does the event `share_changed`, at most five a second: whoever missed one is right again with the next. An answer and an event may overtake each other, so every state has a number (`revision`), and the window keeps the newest. The event `clip_changed` brings a clip whose `shared` is new or gone.

`connect`, `link` and `delete` wait for the internet, 20 s at worst. They have a lane of their own on each connection, so that `clip` and `arm` never wait behind them.

## 10. Privacy

The README says that Trix speaks to GitHub only. It will say: and to `discord.com`, once you have added a channel, when you press Send, copy a link or delete a post. Two crates have an HTTP client then, each for one address.

## 11. Testing

- **A Discord of our own** in the tests: a small server on this PC that answers like the real one, with every answer of §7, slow and broken connections included. Only tests can point `trix-share` at it; the program that ships cannot be made to speak to another host.
- **Shrinking** with real files: under the limit, plays to the end, picture and sound together, same number of frames, how much was lost against the original. On both graphics cards, and fifty times in a row without a hang.
- **The recorder beside it**: no lost frames while a clip is shrunk, and no memory or handles left after twenty of them.
- **Cancel, Quit, a hung and a crashed helper**: the recorder goes on, nothing stays in `%TEMP%`.
- **The secret**: a search for the token in every log, answer, file and diagnostic of a run.
- **By the user**: 5 to 10 minutes with a webhook of their own, pasted into Trix. That is the only time something is really posted.

## 12. Not in it

More than one channel, a text to type for each post, screenshots, sending by itself after a clip, waiting until the game is closed, other services. A game that is played online may lag while a clip is on its way, because the upload uses the same line; Trix does not hold back for that.
