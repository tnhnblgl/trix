<div align="center">

<img src="assets/logo-transparent.png" width="80" alt="Trix logo">

# Trix

**A GPU-resident modern game clip recorder for Windows, for people whose PC cannot spare the frames.**

[![Version](https://img.shields.io/badge/version-1.6.1-2b7fff)](https://github.com/tnhnblgl/trix/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6)](#requirements)
[![Rust](https://img.shields.io/badge/rust-2024%20edition-CE422B)](https://www.rust-lang.org/)
[![Tests](https://img.shields.io/badge/tests-1144%20passing-3fb950)](#verification)
[![License](https://img.shields.io/badge/license-MIT-3fb950)](LICENSE)

</div>

---

Trix keeps the last few seconds of your screen in a compressed ring buffer and writes them to a
file when you press a key. Capture, colour conversion and H.264 encoding all happen on the GPU —
a raw frame never crosses the bus into system RAM.

The measured cost to your game is **p99 ≤ 4 ms per frame against a 16.7 ms budget** — from an
**8.46 MB** install that holds **13.2 MB** of memory while recording, needs no runtime, and has no
account to create.

## Why Trix exists

Screen recorders are built for machines that can afford them. The usual design copies each frame
out of VRAM into system memory so the CPU can encode it — roughly 475 MB/s of bus and memcpy
traffic for a 1080p60 BGRA stream — and wraps the whole thing in a desktop app that spends the
frames the recorder just saved.

On a low-end PC that is the difference between playable and not. Trix is the recorder for that
machine: the pipeline never leaves the GPU, the window is native code without a browser in it, and
the background recorder blocks in the kernel at 0% CPU until Windows hands it a frame.

## Measured performance

All figures below were produced by the engine's own `stats` module — a fixed-bucket latency
histogram on the capture hot path plus OS process counters (`K32GetProcessMemoryInfo`) paired with
DXGI per-process video memory (`IDXGIAdapter3::QueryVideoMemoryInfo`). The self-report was
validated against an external `Get-Process WorkingSet64` probe and matched to 0.1 MB.

**Test configuration:** 1920×1200 @ 60 fps, 8 Mbps VBR, Intel QuickSync H.264 MFT, integrated
UMA adapter.

| Metric | Measured | Context |
| --- | --- | --- |
| Per-frame capture cost — replay | **p50 ≤ 2 ms · p99 ≤ 4 ms · max 5.8 ms** | 1,472 frames, 0 dropped |
| Per-frame capture cost — record | **p50 ≤ 1 ms · p99 ≤ 2 ms · max 2.8 ms** | 988 frames, 0 dropped |
| Frame budget at 60 fps | 16.7 ms | the numbers above are the share Trix occupies |
| CPU-side memory | **13.2 MB** | exactly measured replay ring, video + audio |
| Process working set | ~174 MB replay / ~170 MB record | mostly UMA GPU surfaces — see note |
| Frame pacing on a 165 Hz panel | **59.9 fps at `fps=60`**, 0 dropped | uncapped capture would encode at 165 |
| Install size | **8.46 MB** | three binaries, no runtime to install |
| Idle CPU | 0% | every thread blocks on an OS event |

> **On the working set number, honestly.** 174 MB looks bad next to the 13.2 MB ring, and the gap
> is a measurement artifact worth explaining rather than hiding. The capture adapter here is an
> integrated GPU with unified memory, so GPU-accessible surfaces — the WGC frame pool, NV12
> staging, encoder surfaces — are charged to the process working set even though they are not
> heap. DXGI's in-process query reports only the ~67–70 MB *dedicated* segment and returns 0 for
> the *shared* segment, so roughly 83 MB of real GPU allocation is invisible from inside the
> process. `working set − dedicated` is therefore an upper bound on CPU-side RAM, not the heap.
> The honest CPU-side figure is the exactly-measured ring, and it reconciles with an earlier
> external perfmon run that put CPU-side at ~8 MB. On a discrete GPU the same field undercounts
> instead. It is a bound either way, and the ring is the number to trust.

Two performance regressions were found and fixed by measurement rather than guesswork, and both
are documented in [`PLAN.md`](PLAN.md): an idle replay session leaking ~190 KB/s (working set
134 → 244 MB), and "Trix slightly reduces fps in games", which turned out to be three independent
root causes — no fps pacing on high-refresh panels, GPU scheduling priority parity with the game,
and DWM frame-pool copies at full refresh rate.

## Trix vs Medal.tv

Same job — the last few seconds of your game, saved on a keypress — at a fraction of the cost.

| | Trix | Medal.tv |
| --- | --- | --- |
| Memory while recording | **13.2 MB** | 400–500 MB |
| Install size | **8.46 MB** | 300–600 MB |
| A 15-second clip on disk | **~20 MB** | ~100 MB |
| Cost to your frame rate | **p99 ≤ 4 ms** of a 16.7 ms frame | Encoder runs at parity with your game |
| Account | **Not required — none exists** | Required for cloud and sharing |
| Your clips | **Plain `.mp4`, on your disk** | Local, plus a cloud library |
| Source | **MIT, all of it** | Closed |

That 8.46 MB does the same hardware-accelerated H.264 encode a 300 MB install does. The difference
is that Trix refuses to copy a frame into system RAM to get there — capture, colour conversion and
encode all stay on the GPU, and only compressed packets ever reach memory. That is the whole reason
the numbers above are what they are.

**Five times smaller clips at the same 60 fps.** Trix ships at 8 Mbps VBR with rate control forced
through `ICodecAPI` rather than requested politely, so a 15-second clip lands around 20 MB instead
of filling your drive at a bitrate you never asked for. Your library holds five times the clips per
gigabyte, and every one of them is a plain `.mp4` you can drag anywhere.

**Your game gets the GPU first.** Capture runs at below-normal GPU scheduling priority, so when the
GPU is contended the cost lands on Trix as a dropped capture frame — never on your frame rate. On a
165 Hz panel the pacer holds encoding to exactly the 60 fps you configured instead of chasing the
compositor to 165. Measured: p99 ≤ 4 ms of a 16.7 ms budget, 0 dropped frames across 1,472.

**Nothing to sign up for, nothing phoning home.** No account, no telemetry, no analytics, no feed.
Unzip 8.46 MB, press Start, press `Alt+F10`. The clip is already on your disk.

> *Medal figures are typical values for a current Windows desktop install; Trix figures are measured
> by the methodology above.*

## Architecture

```
 GPU framebuffer
       │
       ▼
  WGC capture ──────► VideoProcessorBlt ──────► Media Foundation ──────► H.264 packets
  (VRAM texture)       BGRA→NV12, on GPU        hardware encoder            ~1 MB/s
                                                                               │
  WASAPI loopback ─┐                                                           │
  + microphone     ├──► f32 PCM, wait-free SPSC ring ──────────────────┐       │
                   ┘                                                   ▼       ▼
                                                                  ┌────────────────┐
                                                                  │  replay ring   │
                                                                  │   compressed   │
                                                                  │    packets     │
                                                                  └───────┬────────┘
                                                                          │ hotkey
                                                                          ▼
                                                                       clip.mp4
```

Three decisions define the engine. Everything else follows from them.

**1 — Frames never touch the CPU.** The pipeline is GPU-resident end to end. Only encoded packets
(~1 MB/s at 8 Mbps) ever enter system memory. This single decision is what makes both the memory
footprint and the no-stutter promise achievable on low-end hardware. The one deliberate exception
is clip thumbnails, which stage exactly one frame per clip and free it immediately — paid once per
clip rather than once per frame, and measured at zero dropped frames across ten back-to-back clips.

**2 — Media Foundation, never FFmpeg.** MF's hardware MFTs are thin OS wrappers around the same
NVENC / AMF / QuickSync silicon FFmpeg would drive, and its SinkWriter does hardware encode *and*
MP4 muxing in one API. Zero external DLLs, zero C toolchain, and vendor fallback is automatic. An
FFmpeg build would have added 15–70 MB of DLLs to an 8 MB product.

**3 — Native threads, no async runtime.** The engine is a handful of long-lived threads that block
on OS events. Tokio would have bought nothing and added scheduler jitter, binary size and RAM.

| Thread | Blocks on | Priority | Job |
| --- | --- | --- | --- |
| VideoCapture | WGC `FrameArrived` | Above-normal | Grab texture, stamp with QPC, forward the *handle* |
| AudioCapture | WASAPI event handle | Time-critical | Pull loopback packets, stamp, push to ring |
| Encoder | Channel recv | Above-normal | Feed textures and PCM to the encoder |
| Control | Hotkey message loop | Normal | Parse commands, trigger clip flush, shut down |
| Main | Join handles | Normal | Config, spawn, supervise, teardown |

Two contracts hold the whole thing together. **No allocation on the hot path** — every buffer is
created at startup, and the steady state allocates nothing. **Backpressure means drop, never
stall** — the capture thread never waits on the encoder, because a dropped recording frame is
invisible but a stalled capture thread back-pressures the compositor and stutters the game.

## Features

- **Replay buffer** — the last N seconds are always in memory; one key writes them to disk.
- **Screenshots** — one key saves a picture off the same live capture and puts it on your clipboard.
- **Trimming** — stream-copy export, so a trim finishes in under a second and loses no quality.
- **Share to Discord** — one button sends a clip to the channel you have set up. If your server
  does not take a file that large, Trix makes a smaller copy on the GPU, or sends the part you
  choose; your own file stays as it is. Afterwards the page of the clip opens the post, copies the
  link of the video or deletes the post. Nothing is ever sent by itself.
- **Per-game settings** — a game can have its own buffer length, frame rate, bitrate, capture
  method and sound levels. They count from when it comes to the front until you have closed it, and
  its clips are named after it. Trix asks Windows which program is in front and never touches the
  game.
- **Hardware encode** on any Intel, AMD or NVIDIA GPU from roughly the last decade.
- **Audio** — system sound and microphone on independent levels; 0 is a real off switch, not a
  mute, and Trix never opens the device at 0. Choose a microphone in Settings and check its
  captured level while armed. Disconnected audio devices reconnect automatically without
  clearing the replay buffer. The meter only measures while Settings is visible.
- **GPU priority** defaults to below-normal, so contention costs a capture frame, not your fps.
- **Two ways to hear a hotkey** — the system hotkey table, or a low-level keyboard hook for the
  keys a game or an overlay takes first. Trix says which combinations actually bound.
- **One program**: `Trix.exe` is the window, and in the background the recorder with its tray
  icon. The two talk over a documented control socket.
- **Discord presence**, over Discord's local named pipe — no network, no clip data.
- **In-app updates**, verified against a published `SHA256SUMS.txt`.

## Requirements

- Windows 10 or 11, 64-bit.
- A GPU with a hardware H.264 encoder — any Intel, AMD or NVIDIA graphics from roughly the last
  decade qualifies.

No runtime to install; the Visual C++ libraries are linked in. Verified on Intel QuickSync and on
AMD RX 6650 XT and RX 550 under Windows 10 19045.

## Install

Download the latest zip from [Releases](https://github.com/tnhnblgl/trix/releases), unzip it into
one folder, and run `Trix.exe`. It starts the background recorder for you.

Windows SmartScreen will warn you the first time, because these binaries are not code-signed:
**More info → Run anyway**.

| Default | Value |
| --- | --- |
| Replay length | 15 seconds |
| Frame rate | 60 fps |
| Bitrate | 8000 kbps, variable |
| Clip hotkey | `Alt+F10` |
| Screenshot hotkey | `Alt+F8` |
| Clips folder | `%USERPROFILE%\Videos\Trix` |
| Library cap | off — Trix never deletes a clip to save space |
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
| [`trix-daemon`](crates/trix-daemon) | `trix-daemon.exe` | The recorder: control socket, arm/disarm/clip, clip library, config, hotkeys, tray. A program of its own only for the gates below. |
| [`trix-share`](crates/trix-share) | — | Sends one clip to Discord and ends: makes it fit, uploads it. A process of its own, so that neither the internet nor a graphics driver can ever hold up a recording. |
| [`trix-client`](crates/trix-client) | — | Everything a window needs besides being one: finding, starting and talking to the recorder, and updating Trix. |
| [`trix-window`](crates/trix-window) | — | The window, drawn with [gpui](https://crates.io/crates/gpui), on top of `trix-client`. |
| [`trix-app`](crates/trix-app) | `Trix.exe` | All of it as one program: `trix-window`, behind `--background` the recorder of `trix-daemon`, and behind `--share` what sends a clip. |

`trix-window` and `trix-client` **deliberately do not depend on `trix-core`.** Every capability
they have arrives over the control socket, which is the only thing that keeps that socket good
enough for a third-party UI to use. `scripts/ui-isolation.ps1` enforces it.

Roughly 73,000 lines of Rust, tests included, against 256 crates from crates.io in the program.

## Verification

**1144 tests pass, none fail.**

```bash
cargo test --workspace
```

Beyond unit tests, `scripts/` holds the hardware-in-the-loop gates that unit tests cannot cover:

| Script | Proves |
| --- | --- |
| `arm-cycle-leak.ps1` | Repeated arm/disarm cycles do not leak memory or handles |
| `protocol-smoke.ps1` | The control socket honours its documented contract |
| `recorder-states-smoke.ps1` | The recorder says when it is not recording and why, and goes back to it by itself |
| `app-smoke.ps1` | The app with its real window: first run, pill, keyboard, second start, crashes, quitting, everything that can be done with clips, on the page of one and with screenshots, settings and how a recording takes them up, a game with settings of its own, another recorder in the way |
| `measure-window.ps1` | What the window costs while it is open, against the limits in its spec |
| `recorder-cost.ps1` | What recording costs: memory, CPU, lost frames |
| `ui-isolation.ps1` | The window has not grown a dependency on the engine or on the recorder, and the recorder none on the internet |
| `update-rehearsal.ps1` | The updates, with the updater that is on users' computers: from 1.x to this build, from one 2.x to the next, and those that fail |
| `window-gates.ps1` | The four above that open the window, one after the other, for a computer nobody uses meanwhile |
| `daemon-smoke.ps1` | The daemon starts, arms, clips and shuts down cleanly |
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

Trix has no account, no telemetry and no analytics. It speaks to the internet for two things only:

- **Updates**, with `github.com` and `api.github.com`: to ask whether a newer version exists, and
  to fetch it. The check can be turned off in Settings.
- **Sharing**, with `discord.com`, and only once you use it: when you set up a channel, send a
  clip, copy the link of one or delete its post. What goes out is the clip, its name if you gave it
  one, and the name of the game. The address of your channel is encrypted by Windows for your
  account, and Trix never shows it again and never logs it.

Discord presence talks to a named pipe owned by the Discord client on the same PC and sends nothing
about you or your clips.

Two crates in the workspace have an HTTP client, one for each of these: `trix-client` and
`trix-share`. The recorder has none, and `scripts/ui-isolation.ps1` keeps it that way. Everything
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
no pointer in them — and that is the whole of the trade. It records at full speed; if you tried it
before 1.1.1 and found it choppy, that was a bug in Trix and it is fixed.

### I press my clip key in a game and nothing happens

There are two different faults behind this and they need opposite diagnoses.

The combination may already belong to another program — NVIDIA's overlay owns Alt+F10 on a great
many machines. `RegisterHotKey` is refused outright in that case and Trix never sees the key again.
Since 1.2.0 the Clip hotkey row says so in red instead of leaving you with a key that quietly does
nothing, so look there first.

Or the reservation succeeded and something takes the keystroke before Windows' hotkey table is
reached. This one is harder to spot, because nothing is wrong: no warning appears, and the row's
Test button still lights up when you press the combination in Settings, where no game is in front.
Only the game ignores you. Confirmed in Euro Truck Simulator 2, where Trix held the key throughout
and never saw a single press.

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
- **Fullscreen-exclusive games bypass WGC.** Most modern titles use borderless or flip-model
  presentation and capture fine.

## Documentation

- [`PLAN.md`](PLAN.md) — engine architecture, the phased roadmap, and the full measurement log
  including every performance regression found and how it was root-caused.
- [`docs/superpowers/specs/`](docs/superpowers/specs/) — design specs for the desktop UI, trimming,
  Discord presence and screenshots.
- [`docs/ship/README.txt`](docs/ship/README.txt) — the user-facing readme that ships in the zip.

## License

MIT. See [`LICENSE`](LICENSE).
