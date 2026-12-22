//! Measurement probe for the vsync patch in vendor/gpui_platform_windows.
//!
//! PROBE_MODE=animate  requests a frame on every render and prints renders/s
//!                     and the longest gap between renders once per second.
//! PROBE_MODE=slow     like animate, but each render busy-waits PROBE_SLOW_MS
//!                     (default 8), longer than a 165 Hz refresh.
//! PROBE_MODE=tick     updates the view once per second, like a clock.
//! PROBE_MODE=static   never updates after the first frame.
//! PROBE_MODE=reenter  draws the window itself, as gpui does on a key press, and
//!                     has Windows deliver the paint messages while that draw
//!                     still runs, when gpui cannot serve them. Fails if the
//!                     frame asked for meanwhile never comes.
//! PROBE_SECONDS=n     quits after n seconds.

use gpui::{App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size};
use gpui_platform::application;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{GetUpdateRect, UpdateWindow};

/// Whether the frame asked for in `PROBE_MODE=reenter` came.
static SERVED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Animate,
    Slow,
    Tick,
    Static,
    Reenter,
}

struct Probe {
    mode: Mode,
    tick: u64,
    renders: u32,
    window_start: Instant,
    last_render: Option<Instant>,
    max_gap: Duration,
    slow: Duration,
    reenter: bool,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        if let Some(last) = self.last_render {
            self.max_gap = self.max_gap.max(now - last);
        }
        self.last_render = Some(now);
        self.renders += 1;
        if std::mem::take(&mut self.reenter) {
            reenter(window);
        }
        if self.mode == Mode::Slow {
            let busy_until = now + self.slow;
            while Instant::now() < busy_until {
                std::hint::spin_loop();
            }
        }
        if self.mode == Mode::Animate || self.mode == Mode::Slow {
            window.request_animation_frame();
            let elapsed = now - self.window_start;
            if elapsed >= Duration::from_secs(1) {
                eprintln!(
                    "renders/s {:.1}  max gap {:.1} ms",
                    self.renders as f64 / elapsed.as_secs_f64(),
                    self.max_gap.as_secs_f64() * 1000.0
                );
                self.renders = 0;
                self.window_start = now;
                self.max_gap = Duration::ZERO;
            }
        }
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x202020))
            .text_color(rgb(0xffffff))
            .text_xl()
            .child(format!("frame probe, tick {}, renders {}", self.tick, self.renders))
    }
}

/// Asks for a frame and then delivers every paint message the vsync thread
/// causes at once, in the middle of the draw, until no request can be left over.
fn reenter(window: &Window) {
    let asked = Instant::now();
    window.on_next_frame(move |_, _| {
        SERVED.store(true, Ordering::SeqCst);
        eprintln!("frame came after {:.0} ms", asked.elapsed().as_secs_f64() * 1000.0);
    });
    let Ok(RawWindowHandle::Win32(handle)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) else {
        panic!("not a Win32 window");
    };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    let mut painted = 0;
    while asked.elapsed() < Duration::from_millis(200) {
        if unsafe { GetUpdateRect(hwnd, None, false).as_bool() } {
            unsafe { UpdateWindow(hwnd).ok().expect("UpdateWindow") };
            painted += 1;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    eprintln!("paint messages delivered during the draw: {painted}");
}

fn main() {
    let mode = match std::env::var("PROBE_MODE").as_deref() {
        Ok("animate") => Mode::Animate,
        Ok("slow") => Mode::Slow,
        Ok("tick") => Mode::Tick,
        Ok("reenter") => Mode::Reenter,
        _ => Mode::Static,
    };
    let slow = Duration::from_millis(
        std::env::var("PROBE_SLOW_MS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(8),
    );
    let seconds = std::env::var("PROBE_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok());
    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(500.), px(300.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|cx| {
                    if mode == Mode::Tick {
                        cx.spawn(async move |this, cx| {
                            loop {
                                cx.background_executor().timer(Duration::from_secs(1)).await;
                                if this
                                    .update(cx, |this: &mut Probe, cx| {
                                        this.tick += 1;
                                        cx.notify();
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        })
                        .detach();
                    }
                    Probe {
                        mode,
                        tick: 0,
                        renders: 0,
                        window_start: Instant::now(),
                        last_render: None,
                        max_gap: Duration::ZERO,
                        slow,
                        reenter: false,
                    }
                })
            },
        )
        .detach_and_log_err(cx);
        if mode == Mode::Reenter {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_millis(600)).await;
                cx.update(|cx| {
                    for window in cx.windows() {
                        let drawn = window.update(cx, |root, window, cx| {
                            let probe = root.downcast::<Probe>().expect("the probe");
                            probe.update(cx, |probe, cx| {
                                probe.reenter = true;
                                cx.notify();
                            });
                            window.draw(cx).clear(cx);
                        });
                        drawn.expect("the window is open");
                    }
                });
            })
            .detach();
        }
        if let Some(seconds) = seconds {
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(seconds))
                    .await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        }
        cx.activate(true);
    });
    if mode == Mode::Reenter && !SERVED.load(Ordering::SeqCst) {
        eprintln!("FAIL: the frame asked for during the draw never came");
        std::process::exit(1);
    }
}
