<div align="center">

<img src="assets/logo-transparent.png" width="80" alt="Trix logo">

# Trix

**A GPU-resident modern game clip recorder for Windows, for people whose PC cannot spare the frames.**

[![Version](https://img.shields.io/github/v/release/tnhnblgl/trix?label=version&color=2b7fff)](https://github.com/tnhnblgl/trix/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6)](#requirements)
[![Rust](https://img.shields.io/badge/rust-2024%20edition-CE422B)](https://www.rust-lang.org/)
[![Tests](https://img.shields.io/badge/tests-1100%2B%20passing-3fb950)](#verification)
[![License](https://img.shields.io/badge/license-MIT-3fb950)](LICENSE)

</div>

---

Trix keeps the last few seconds of your screen in a compressed ring buffer and writes them to a
file when you press a key. Capture, colour conversion and H.264 encoding all happen on the GPU —
while Trix records, no raw frame crosses the bus into system RAM.

The measured work for one frame is **p99 ≤ 2 ms on an NVIDIA card and ≤ 4 ms on Intel graphics, of
the 16.7 ms a frame lasts at 60 fps**. It takes a single program of **under 20 MB** and **89 MB** of
memory while recording — 174 MB on Intel graphics, which have no memory of their own — needs no
runtime, and has no account to create.

## Why Trix exists

Screen recorders are built for machines that can afford them. The usual design copies each frame
out of VRAM into system memory so the CPU can encode it — roughly 475 MB/s of bus and memcpy
traffic for a 1080p60 BGRA stream — and wraps the whole thing in a desktop app that spends the
frames the recorder just saved.

On a low-end PC that is the difference between playable and not. Trix is the recorder for that
machine: the pipeline never leaves the GPU, the window is native code without a browser in it, and
the background recorder blocks in the kernel at 0% CPU until Windows hands it a frame.

## Measured performance

The recorder itself counts its work per frame and the frames it had to drop, in a fixed-bucket
histogram on the capture path. Memory and processor time are read from outside, by
`scripts/recorder-cost.ps1` and `scripts/measure-window.ps1`, which you can run on your own PC.

**Test configuration:** a laptop with an i7-14650HX and both graphics cards below, Windows 11,
1920×1200 at 60 fps, 8 Mbps VBR, on 2026-12-23. The picture changed without a break, in a small test
window rather than a game. The recorder ran on the processor's small cores, because that is where
Windows 11 puts a program nobody can see; on the large ones a frame takes half as long.

| While recording | NVIDIA RTX 5060 Laptop | Intel UHD |
| --- | --- | --- |
| Work per frame, of 16.7 ms | **p50 ≤ 1 ms · p99 ≤ 2 ms · max 2.8 ms** | **p50 ≤ 2 ms · p99 ≤ 4 ms · max 8.7 ms** |
| Frames dropped, all runs of that day | **0** of 5,171 | **0** of 4,885 |
| Processor | 7% of one core | 11% of one core |
| Memory | **89 MB** | **174 MB** — see note |
| Graphics memory | 58–67 MB | 83–92 MB, within the 174 |

| Everything else | Measured | Context |
| --- | --- | --- |
| Not recording | **13.4 MB** · 0.1% of one core | every thread blocks on an OS event |
| The window, while it is open | **68 MB** · 0.1% of one core | while nothing moves; 142 MB with a clip playing. The window of 1.6.1 took 372–388 MB |
| From opening Trix to its content | **0.22 s** | warm start, 200 clips in the library |
| Frame pacing on a 165 Hz panel | **59.9 fps at `fps = 60`** | uncapped capture would encode at 165; measured on 2026-07-24 |
| Size | **under 20 MB** | one program, no runtime to install |

> **On the memory numbers, honestly.** Intel graphics have no memory of their own. What Trix keeps
> on the GPU — the captured picture, the textures for the encoder, the encoder's working space —
> lies in your RAM there and is charged to the process: 83–92 MB of the 174. A card with its own
> memory holds that itself. Most of the rest is the graphics driver, which Windows loads into every
> program that uses the GPU. The buffer is the small part: at the default bitrate the last 15
> seconds, the 3 before them so that a clip can begin on a keyframe, and the sound come to about
> 21.5 MB.

Two performance regressions were found and fixed by measurement rather than guesswork, and both
are documented in [`PLAN.md`](PLAN.md): an idle replay session leaking ~190 KB/s (working set
134 → 244 MB), and "Trix slightly reduces fps in games", which turned out to be three independent
root causes — no fps pacing on high-refresh panels, GPU scheduling priority parity with the game,
and DWM frame-pool copies at full refresh rate.

## Trix vs Medal.tv

Same job — the last few seconds of your game, saved on a keypress — at a fraction of the cost.

| | Trix | Medal.tv |
| --- | --- | --- |
| Memory while recording | **89 MB** · 174 MB on Intel graphics | 400–500 MB |
| Install size | **under 20 MB** | 300–600 MB |
| A 15-second clip on disk | **15–20 MB** | ~100 MB |
| Cost to your game | **p99 ≤ 4 ms** of a 16.7 ms frame, at a lower GPU priority than your game | Encoder runs at parity with your game |
| Account | **Not required — none exists** | Required for cloud and sharing |
| Your clips | **Plain `.mp4`, on your disk** | Local, plus a cloud library |
| Source | **MIT, all of it** | Closed |

Those few megabytes do the same hardware-accelerated H.264 encode a 300 MB install does. The
difference is that Trix refuses to copy a frame into system RAM to get there — capture, colour
conversion and encode all stay on the GPU, and only compressed packets ever reach memory.

**Five times smaller clips at the same 60 fps.** Trix ships at 8 Mbps VBR with rate control forced
through `ICodecAPI` rather than requested politely, so a 15-second clip lands between 15 and 20 MB
instead of filling your drive at a bitrate you never asked for. Your library holds five times the
clips per gigabyte, and every one of them is a plain `.mp4` you can drag anywhere.

**Your game gets the GPU first.** Capture runs at below-normal GPU scheduling priority, so when the
GPU is contended the cost lands on Trix as a dropped capture frame, not on your frame rate. On a
165 Hz panel the pacer holds encoding to the 60 fps you configured instead of chasing the compositor
to 165. Measured: p99 ≤ 4 ms of a 16.7 ms frame on the slower of the two cards above, and 0 dropped
frames across 10,056.

**Nothing to sign up for, nothing phoning home.** No account, no telemetry, no analytics, no feed.
Unzip, open `Trix.exe`, press `Alt+F10`. The clip is already on your disk.

> *Medal figures are typical values for a current Windows desktop install; Trix figures are measured
> by the methodology above.*

## Architecture

```
 GPU framebuffer
       │
       ▼
  WGC or Desktop ───► VideoProcessorBlt ──────► Media Foundation ──────► H.264 packets
  Duplication          BGRA→NV12, on GPU        hardware encoder            ~1 MB/s
  (VRAM texture)                                                               │
                                                                               │
  WASAPI loopback ─┐                                                           │
  + microphone     ├──► a level each, mixed to 16-bit PCM ─────────────┐       │
                   ┘                                                   ▼       ▼
                                                                  ┌────────────────┐
                                                                  │  replay ring   │
                                                                  │ in system RAM  │
                                                                  └───────┬────────┘
                                                                          │ hotkey
                                                                          ▼
                                                                       clip.mp4
                                                                      H.264 + AAC
```

Three decisions define the engine. Everything else follows from them.

**1 — Frames never touch the CPU.** The pipeline is GPU-resident end to end. Only encoded packets
(~1 MB/s at 8 Mbps) and the sound ever enter system memory. This single decision is what makes the
no-stutter promise achievable on low-end hardware. The one deliberate exception is a single frame per
key press: the picture a clip has in the library, or the screenshot itself. Measured at zero dropped
frames across ten back-to-back clips.

**2 — Media Foundation, never FFmpeg.** MF's hardware MFTs are thin OS wrappers around the same
NVENC / AMF / QuickSync silicon FFmpeg would drive, and its SinkWriter writes the MP4 and turns the
sound into AAC. Zero external DLLs, and vendor fallback is automatic. An FFmpeg build would have
added 15–70 MB of DLLs to a program of under 20 MB.

**3 — Native threads, no async runtime.** The engine is a handful of long-lived threads that block
on OS events. Tokio would have bought nothing and added scheduler jitter, binary size and RAM.

| Thread | Blocks on | Job |
| --- | --- | --- |
| Capture | The next picture from WGC or Desktop Duplication | Skip what comes too early, convert it, hand the *texture* to the encoder, collect finished packets, mix the sound, evict what is too old |
| `trix-audio`, `trix-mic` | WASAPI event handle | Pull packets and stamp them with the clock the video uses |
| `trix-engine` | Channel recv | Start, stop, write a clip from a copy of the ring, begin again when capture dies |
| `trix-window` | Window messages | Tray icon and hotkeys |
| `trix-client` | The control socket | Answer one connected program, such as Trix's own window |

Two contracts hold the whole thing together. **The GPU's textures are made once** — four NV12 targets
exist from the start of a recording and are used in turn, so a long session takes no more graphics
memory than a short one. **Backpressure means drop, never stall** — the capture thread never waits on
the encoder, because a dropped recording frame is invisible but a stalled capture thread
back-pressures the compositor and stutters the game.

## Features

- **Replay buffer** — the last N seconds are always in memory; one key writes them to disk. Trix is
  ready as soon as it is open. If recording ever stops, it says why and goes back to it by itself.
- **Library** — your clips by day, with a muted preview right in the list. Play them, rename them,
  mark favourites, delete one or many. A size limit, if you set one, deletes the oldest clips and
  spares your favourites.
- **Trimming** — stream-copy export, so a trim finishes in under a second and loses no quality. The
  timeline shows where the cut will really be.
- **Screenshots** — one key saves a picture off the same live capture and puts it on your clipboard.
- **Share to Discord** — one button sends a clip to the channel you have set up. If your server
  does not take a file that large, Trix makes a smaller copy on the GPU, or sends the part you
  choose; your own file stays as it is. Afterwards the page of the clip opens the post, copies the
  link of the video or deletes the post. Nothing is ever sent by itself.
- **Per-game settings** — a game can have its own buffer length, frame rate, bitrate, capture
  method and sound levels. They count from when it comes to the front until you have closed it, and
  its clips are named after it. Trix asks Windows which program is in front and never touches the
  game.
- **Hardware encode** on any Intel, AMD or NVIDIA GPU from roughly the last decade.
- **Audio** — system sound and microphone on independent levels from 0 to 200; 0 is a real off
  switch, not a mute, and Trix never opens the device at 0. Choose a microphone in Settings and watch
  its level there while Trix is recording; it is only measured while you can see it. Disconnected
  audio devices reconnect automatically without clearing the replay buffer.
- **A native window** — drawn on the GPU, without a browser in it. It works with the keyboard alone
  and with a screen reader. Close it, and the recorder goes on behind its tray icon.
- **GPU priority** defaults to below-normal, so contention costs a capture frame, not your fps.
- **Two ways to hear a hotkey** — the system hotkey table, or a low-level keyboard hook for the
  keys a game or an overlay takes first. Trix says which combinations actually bound.
- **One program**: `Trix.exe` is the window, and in the background the recorder with its tray
  icon. The two talk over a documented control socket.
- **Discord presence** — a card on your profile names the game you play and shows its logo. Trix
  knows more than 20,000 games by itself, and one that is new on Steam from the day it comes out.
- **In-app updates**, verified against a published `SHA256SUMS.txt`. Nothing is downloaded until you
  press Update.

## Requirements

- Windows 10 or 11, 64-bit.
- A GPU with a hardware H.264 encoder — any Intel, AMD or NVIDIA graphics from roughly the last
  decade qualifies.

No runtime to install; the Visual C++ libraries are linked in. 2.0 is verified on NVIDIA and Intel
graphics under Windows 11, and 1.x was on AMD RX 6650 XT and RX 550 under Windows 10 19045 as well.

## Install

Download `Trix-<version>-Windows.zip` from [Releases](https://github.com/tnhnblgl/trix/releases),
unzip it into a folder of its own, and run `Trix.exe`. The first time, it asks which screen you play
on. From then on `Alt+F10` saves a clip whenever Trix is open, and closing the window does not stop
it: it goes on behind its icon beside the clock.

Windows SmartScreen will warn you the first time, because Trix is not code-signed:
**More info → Run anyway**.

Coming from 1.x, stop recording and press **Update** in Trix. Your clips and settings stay where they
are.

| Default | Value |
| --- | --- |
| Replay length | 15 seconds |
| Frame rate | 60 fps |
| Bitrate | 8000 kbps, variable |
| Clip hotkey | `Alt+F10` |
| Screenshot hotkey | `Alt+F8` |
| Clips folder | `%USERPROFILE%\Videos\Trix` |
| PC sound and microphone | both on and as loud as they are: 100 on a scale from 0 to 200 |
| Library limit | off — Trix never deletes a clip to save space |
| GPU priority | low — your game gets the GPU first |

## Build from source

```bash
powershell -ExecutionPolicy Bypass -File scripts/build-app.ps1
```

This makes `target/app/Trix.exe`, which is all of Trix. It needs [rustup](https://rustup.rs), which
fetches the Rust version named in `rust-toolchain.toml`, and the C++ build tools of Visual Studio.

The release profile is hardened: `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`,
`strip = "symbols"`.

## Repository layout

| Crate | Produces | Responsibility |
| --- | --- | --- |
| [`trix-core`](crates/trix-core) | — | The engine: capture, encode, replay ring, mux. |
| [`trix-proto`](crates/trix-proto) | — | Wire types only — `Request`/`Response`/`Event`, `ClipMeta`. serde only, no `windows-rs`, no `unsafe`. |
| [`trix-pipe`](crates/trix-pipe) | — | The named pipe under the protocol, for both ends: waiting for one side never holds up the other, and costs nothing. |
| [`trix-daemon`](crates/trix-daemon) | — | The recorder: control socket, arm/disarm/clip, clip library, config, hotkeys, tray. |
| [`trix-share`](crates/trix-share) | — | Sends one clip to Discord and ends: makes it fit, uploads it. Or asks Steam what a new game is. A process of its own, so that neither the internet nor a graphics driver can ever hold up a recording. |
| [`trix-client`](crates/trix-client) | — | Everything a window needs besides being one: finding, starting and talking to the recorder, and updating Trix. |
| [`trix-window`](crates/trix-window) | — | The window, drawn with [gpui](https://crates.io/crates/gpui), on top of `trix-client`. |
| [`trix-app`](crates/trix-app) | `Trix.exe` | All of it as one program: `trix-window`, behind `--background` the recorder of `trix-daemon`, and behind `--share` what sends a clip. |

`trix-window` and `trix-client` **deliberately do not depend on `trix-core`.** Every capability
they have arrives over the control socket, which is the only thing that keeps that socket good
enough for a third-party UI to use. `scripts/ui-isolation.ps1` enforces it.

Roughly 73,000 lines of Rust, tests included, against 256 crates from crates.io in the program.

## Verification

**More than 1,100 tests pass, none fail.**

```bash
cargo test --workspace
```

Beyond unit tests, `scripts/` holds the hardware-in-the-loop gates that unit tests cannot cover:

| Script | Proves |
| --- | --- |
| `arm-cycle-leak.ps1` | Repeated arm/disarm cycles do not leak memory or handles |
| `recorder-states-smoke.ps1` | The recorder says when it is not recording and why, and goes back to it by itself |
| `app-smoke.ps1` | The app with its real window: first run, pill, keyboard, second start, crashes, quitting, everything that can be done with clips, on the page of one and with screenshots, settings and how a recording takes them up, a game with settings of its own, another recorder in the way |
| `measure-window.ps1` | What the window costs while it is open, against the limits in its spec |
| `recorder-cost.ps1` | What recording costs: memory, CPU, lost frames |
| `ui-isolation.ps1` | The window has not grown a dependency on the engine or on the recorder, and the recorder none on the internet |
| `update-rehearsal.ps1` | The updates, with the updater that is on users' computers: from 1.x to this build, from one 2.x to the next, and those that fail |
| `daemon-smoke.ps1` | The recorder on its own: a clip has all its files, the library stays under its limit and spares favourites, memory stays under its ceilings, a second recorder is kept out |
| `window-gates.ps1` | All of the above that need the screen, one after the other, for a computer nobody uses meanwhile |
| `ship-zip.ps1` | A release zip is refusable — see below |

`ship-zip.ps1` is mostly gates rather than packaging, because a release artifact is the one build
nobody re-checks. It refuses to write a zip unless the working tree is clean, the shipped README
names the version being built, `THIRD-PARTY-NOTICES.txt` names every library in the program, all
tests pass, the staged program reports the expected version, and the zips hold what the updaters
that read them ask for.

The updater is treated as attack surface, since it downloads and executes code. Downloads are
verified against a published `SHA256SUMS.txt`, and release URLs are validated against host
substitution, path traversal, percent-encoded traversal, scheme downgrade and fragment or query
smuggling — each with a test that asserts the malicious URL is refused.

## Privacy

Trix has no account, no telemetry and no analytics. It speaks to the internet for three things only:

- **Updates**, with GitHub (`api.github.com`, `github.com` and, for the file itself,
  `githubusercontent.com`): to ask once per start whether a newer version exists, and to fetch it
  when you press Update. The check can be turned off in Settings.
- **Sharing**, with `discord.com`, and only once you use it: when you set up a channel, send a
  clip, copy the link of one or delete its post. What goes out is the clip, its name if you gave it
  one, and the name of the game. The address of your channel is encrypted by Windows for your
  account, and Trix never shows it again and never logs it.
- **New games**, with `api.steampowered.com`: when you play a game from Steam that is not on Trix's
  own lists yet, it asks Steam's public store what that is, so that the card on your Discord profile
  can name it. What goes out is the number the game has in the store, and nothing about you or your
  Steam account. Trix keeps the answer. With the card turned off it never asks.

Discord presence talks to a named pipe owned by the Discord client on the same PC. The card says that
Trix is running, which game you are playing and since when, and nothing else about you or your clips.
Discord loads the logo of the game itself. To tell a game from Steam, Trix reads the file in which
Steam has written down its name and number, and nothing of the game. The card can be turned off in
Settings.

Two crates in the workspace have an HTTP client: `trix-client` for the updates, and `trix-share` for
the other two. The recorder has none, and `scripts/ui-isolation.ps1` keeps it that way. Everything
else Trix does happens on your machine.

## Troubleshooting

Two things that look like Trix being broken, and are not. Both have a setting.

### Windows draws a yellow border around my screen

That border is Windows' capture indicator, and Trix cannot switch it off. It is a property of the
*display*, not of the recorder: any running application can ask for it, and a `true` from anything
else beats Trix's `false`. So the border can appear because of a program that is not Trix and stay
there for as long as Trix is capturing.

**Settings → Capture → Capture method → Desktop Duplication.** A different capture API that is not
subject to the border at all. It costs the mouse cursor — clips and screenshots taken this way have
no pointer in them — and that is the whole of the trade. It records at full speed.

### I press my clip key in a game and nothing happens

There are two different faults behind this and they need opposite diagnoses.

The combination may already belong to another program — NVIDIA's overlay owns Alt+F10 on a great
many machines. `RegisterHotKey` is refused outright in that case and Trix never sees the key again.
The Clip hotkey row in Settings says so instead of leaving you with a key that quietly does nothing,
so look there first.

Or the reservation succeeded and something takes the keystroke before Windows' hotkey table is
reached. This one is harder to spot, because nothing is wrong: no warning appears, and the row's
Test button still answers "Trix received it" when you press the combination in Settings, where no
game is in front. Only the game ignores you. Confirmed in Euro Truck Simulator 2, where Trix held
the key throughout and never saw a single press.

**Settings → Trix → Hotkey detection → Low level.** It watches the keyboard directly rather than
reserving anything, so it catches the key in both cases, and it passes every key onward, so whatever
else is bound to that combination keeps working — turning it on can only add behaviour.

It is off by default deliberately. Software that watches every keystroke is a shape some anti-cheat
programs distrust; OBS, Discord, Steam and Medal all ship one, which is precedent rather than a
guarantee, and the risk lands on the user rather than on us. A bug we can fix in a patch; a ban we
cannot undo. Neither setting helps if the game runs as administrator and Trix does not — a low-level
hook does not bypass UIPI any more than a hotkey does.

## Known limits

- **Trimming is fast-mode only.** The in point lands on the last keyframe at or before where you
  put it, about a second's grain. Frame-accurate trimming is not in yet.
- **A new recording starts with an empty buffer.** Trix begins one when you change how it records,
  the bitrate for example, and when it changes over to a game with settings of its own. The seconds
  before that are gone.
- **A game is known by its program.** Minecraft Java Edition (`javaw.exe`) looks the same to Trix as
  any other Java program.
- **Fullscreen-exclusive games bypass WGC.** Most modern titles use borderless or flip-model
  presentation and capture fine.

## Documentation

- [`PLAN.md`](PLAN.md) — how the engine was planned and built, and the measurement log including
  every performance regression found and how it was root-caused.
- [`docs/superpowers/specs/`](docs/superpowers/specs/) — the design documents. Those of 2.0 are
  about [the app](docs/superpowers/specs/2026-12-18-trix-native-app-design.md),
  [settings per game](docs/superpowers/specs/2026-12-22-trix-per-game-settings-design.md) and
  [sharing](docs/superpowers/specs/2026-12-23-trix-discord-sharing-design.md). Older ones cover
  sound, screenshots, updates and Desktop Duplication.
- [`docs/ship/README.txt`](docs/ship/README.txt) — the user-facing readme that ships in the zip.

## License

MIT. See [`LICENSE`](LICENSE).
