# Sharing clips to Discord — implementation plan

Design: `docs/superpowers/specs/2026-12-23-trix-discord-sharing-design.md`. Executed inline, in this order, tests first. Nothing is committed until the user asks.

**Goal:** one button sends a clip to the user's Discord channel, made smaller or cut if it does not fit, and gives the video's link, opens the post or deletes it afterwards.

**Architecture:** the window asks, the recorder keeps the channel and the queue, and a program of its own (`Trix.exe --share`) does one job at a time: cut or shrink with `trix-core`, speak to Discord with `trix-share`. It gets its job as a line of JSON on its input and tells how far it is on its output.

## Constraints

- As in the plans before: `trix-window` never links the recorder; no `unwrap`, `json!` or panicking index on a path a pipe message or a user reaches; zero warnings; English UI.
- `trix-daemon` never links `trix-share` or an HTTP client. `scripts/ui-isolation.ps1` checks it.
- Nothing visible, no recording and no sound on the user's computer. No test speaks to the real Discord.
- The webhook's address is in no log, answer, event, error text or diagnostic.

## Decisions made while planning

1. **The recorder cannot read the address itself.** The helper checks it, encrypts it with DPAPI and hands back the sealed form; the recorder stores that and gives it to the next helper. The plain address passes through the recorder once, from the pipe to the helper's input.
2. **What fits, and what a clip would become, is one function in `trix-proto`.** The window says it before the button is pressed, the helper does it.
3. **`share_changed` carries the whole state** (channel, level, limit, all jobs), as `games_changed` does, and not one job. A client that missed one is right again with the next. A clip whose `shared` changed is told with a new event, `clip_changed`.
4. **A job keeps what it was asked for** (shrink, part), so "Try again" sends the same. A failed one stays until it is closed or tried again. One that failed while nobody was connected is marked, and the next window says it once.
5. **Two lanes for long requests on a connection.** Today they wait for each other. `share.connect`, `share.link` and `share.delete` wait for the internet, 20 s at worst, and `clip` and `arm` must not wait behind that.
6. **`Shared.in_thread`** says whether Discord wants to be told the channel with every question about the post (threads and forum posts), instead of guessing it from the ids.
7. **The helper ends itself** as soon as its input ends, with `TerminateProcess` from a thread of its own: `exit` runs the graphics driver's farewell, which can hang.
8. **Silence:** the recorder ends a helper it has not heard of for 30 s. Where the helper knows that it has to wait longer (Discord's pause, the answer to a large upload) it says so first.
9. **The gateway time-out (504) counts as "the connection broke after the whole file went out"**: the post may be there, so it is not sent again by itself.
10. **The picture always goes through the video processor** into textures of our own, also when its size stays: decoders hand out slices of an array, and the encoder's own code expects single textures.

## Files

| | |
|---|---|
| `trix-proto/src/share.rs` | new: `Shared`, the state on the pipe, jobs, limits, what a clip becomes |
| `trix-proto/src/{command,message}.rs` | eight commands, `shared` in a clip |
| `trix-core/src/share.rs` | new: `share.toml`; the lines between recorder and helper |
| `trix-core/src/export.rs` | bytes before each keyframe |
| `trix-core/src/shrink.rs` | new: decode, scale, encode anew, within a limit |
| `trix-share/src/{lib,address,sealed,discord,body,work}.rs` | new crate: the helper |
| `trix-share/examples/helper.rs`, `tests/` | the helper against a Discord of our own |
| `trix-daemon/src/share.rs`, `helper.rs` | new: channel and queue; the process |
| `trix-daemon/src/{dispatch,pipe,state,run,tray,window,programs}.rs` | commands, lanes, `clip_changed`, "Quit and stop sending" |
| `trix-app/src/{role,start}.rs` | `--share` |
| `trix-client/src/post.rs` | new: opens a post, in Discord or in the browser |
| `trix-window/src/model/sharing.rs`, `trim.rs` | new: state and words; how large a part is |
| `trix-window/src/views/clips/share.rs` | new: the card |
| `trix-window/src/views/stage/*`, `views/clips/*`, `views/settings/sharing.rs` | trimming for Discord, the button and the menu item, the section |

## Task 1 — the words both sides use (`trix-proto`)

- [x] `Shared` in `ClipMeta`; old metadata is still written byte for byte as before.
- [x] `ShareState`, `Channel`, `Job`, `Stage`; what is on the wire pinned by tests.
- [x] `limit_bytes(level)`; `smaller(limit, length, size, fps, sound) -> Option<Smaller>` with the numbers of design §5.
- [x] The commands of design §9.

## Task 2 — `trix-core`: the file, the lines, the bytes

- [x] `share.toml`: read kindly, written whole, set aside when unreadable.
- [x] `Order` (check, send, link, delete) and `Word` (steps, done, failed) as serde types.
- [x] `library.keyframes` with `bytes`; checked against what `export_fast` really makes.

## Task 3 — `trix-core`: shrinking

- [x] The pipeline, then the limit: measured, made again, three times at most.
- [x] Real files: length, number of frames, sound, below the limit. Quality against the original, on both graphics cards; the 0.045 checked (it is 0.035 now). Fifty in a row.

## Task 4 — `trix-share`

- [x] The address in every form Discord hands out, and what is none. Sealing.
- [x] The Discord of our own; every line of the two tables in design §7; slow, cut and silent connections.
- [x] The helper as a program: input ends, unreadable order, leftovers.

## Task 5 — the recorder

- [x] The process: lines, silence, cancel, crash. Lanes in `pipe.rs`.
- [x] Channel, queue, news for the next window, `clip_changed`, deleting a clip on its way.
- [x] The tray's word for Quit; Quit ends the helper within the time the shutdown has.

## Task 6 — `Trix.exe --share`

- [x] The role; `ui-isolation.ps1`; one test with the real processes, recorder and helper, and the Discord of our own.

## Task 7 — the window's model

- [x] `sharing.rs`: asking, events, which card a clip has, every word on it.
- [x] `trim.rs`: bytes of a part, the last part that fits. `post.rs`.

## Task 8 — the window's views

- [x] The card with all its states, the button, the menu item, the delete question's words.
- [x] The trim band for Discord. The section Sharing. Toasts. Diagnostics.
- [x] Pictures looked at against the approved drafts. Keyboard and screen reader names.

## Task 9 — proof

- [x] Design §11, line by line. The recorder's memory and modules at rest, before and after.
- [x] README, `docs/ship/README.txt`, both designs, this plan.
- [x] Report, and the hand test with a webhook of the user's own: all of it works, 2026-12-23. That was the first time it spoke to the real Discord.

## Results, 2026-12-23, with the final program

1144 Rust tests (983 before this step) passed, no warning; `ui-isolation.ps1`; `update-rehearsal.ps1` (63 checks); the window on the real recorder (3); recorder and helper as two programs, against a Discord of our own (4); the pictures of every screen, those of sharing against the approved drafts. A look for the webhook's token in every file, answer, event and log of a run found nothing.

| | |
|---|---|
| The largest of the user's clips, 36.2 MB and 21 s, made to fit into 20 MB | 94 % of the limit on the Intel card, 97 % on the NVIDIA one; same size and number of pictures, same sound; fifty in a row on each |
| From the button to the channel, without the way through the internet | 8.4 s for that clip |
| Cancel; Quit with a clip on its way | 0.3 s; 0.2 s, and nothing stays behind |
| A recording beside it | None of 2160 pictures lost, on either card, with and without a game that takes all the card has |
| The recorder after twenty clips | 2.8 MB of its own instead of 2.7, 249 handles instead of 243, one thread less, the same 39 libraries |
| The recorder while it records nothing | 13.2 MB, 38 libraries, 2.0 M cycles per second, with and without a channel: as before |

What building it showed, and is in the design now:

| Found | Now |
|---|---|
| The updater, that of 1.x too, trusts only a list of certificates inside the program. Behind a virus scanner that looks into encrypted connections, whose certificate only Windows knows, it cannot find an update. | Windows decides which certificates are good, for updates and for Discord. The feature of `ureq` that sounds made for it (`native-tls-no-default`) builds no encryption in and crashes at the first request; it was in for a minute, and a test in each crate now tries such a connection |
| An answer and the event about the same change can overtake each other, and the window went back to the older one. | Every state has a number (`revision`), and an older one is not taken |
| The recorder ended the helper 30 s after the last byte, although Discord may need longer for its answer. The clip would have been there, and Trix would have said that it was not. | The helper says a second time that it will take longer, once everything is out |
| With a lower priority on the processor, the helper never came to an end beside a game that takes all of it, and even Cancel took half a minute. | The usual priority, on the small cores. That game keeps 99.7 % |
| The recorder's low priority on the graphics card changed nothing that could be measured here. | The helper has it all the same, as the recorder does |
| 0.045 bits per pixel was a guess. Every picture compared with the original's says that a clip keeps its own size longer. | 0.035 |
| Five buttons of the usual width leave Delete alone in a third row, which the user had found odd before. | Narrower ones in that panel, and "Favourite" keeps its word when it is on |

Not run, because it needs the screen: `app-smoke.ps1` has a new check, that an address that is none is refused. It goes with the one run before the release.
