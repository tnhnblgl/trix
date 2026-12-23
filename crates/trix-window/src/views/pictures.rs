//! Pictures of the window, to look at.
//!
//! The renderer is the one of the real window, but nothing is ever shown: it
//! draws for a window that stays hidden, and the recorder exists in memory only.
//!
//! `cargo test -p trix-window pictures -- --ignored` writes them to
//! `target/pictures`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    ClipboardItem, DevicePixels, HeadlessAppContext, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformAtlas, PlatformHeadlessRenderer,
    PlatformInput, Scene, Size, WindowBackgroundAppearance, WindowHandle,
    get_gamma_correction_ratios, point, px, size,
};
use gpui_renderer_d3d11::{D3D11Renderer, D3D11Session, FontRenderingParams};
use image::RgbaImage;
use trix_client::update::UpdateState;
use trix_proto::ClipMeta;
use trix_proto::share::{Channel, Stage as Far};
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WINDOW_EX_STYLE, WS_POPUP};
use windows::core::w;

use super::icons::Icons;
use super::shell::{Shell, bind_keys};
use crate::model::text::{sample, shared};
use crate::model::updates;
use crate::stand_in::{Props, StandIn, program, sample_games, sample_library, sample_shots};
use crate::video::Said;
use crate::video::sample::{picture, thumbnail};

/// Draws for a window that is never shown.
struct Renderer(D3D11Renderer);

impl Renderer {
    fn new() -> anyhow::Result<Self> {
        let window = unsafe {
            let style = WINDOW_EX_STYLE::default();
            CreateWindowExW(
                style,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                64,
                64,
                None,
                None,
                None,
                None,
            )?
        };
        // What DirectWrite says on a Windows nobody has tuned.
        let fonts = FontRenderingParams {
            gamma_ratios: get_gamma_correction_ratios(1.8),
            grayscale_enhanced_contrast: 1.0,
            subpixel_enhanced_contrast: 0.5,
            is_bgr: false,
        };
        Ok(Self(D3D11Session::new(true)?.create_renderer(window, fonts)?))
    }
}

impl PlatformHeadlessRenderer for Renderer {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> anyhow::Result<RgbaImage> {
        self.0.resize(size);
        self.0.render_to_image(scene, WindowBackgroundAppearance::Opaque)
    }

    fn render_scene(&mut self, _: &Scene, _: Size<DevicePixels>) -> anyhow::Result<()> {
        Ok(())
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.sprite_atlas()
    }
}

fn target(folder: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(folder);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::canonicalize(&folder).unwrap()
}

struct Studio {
    cx: HeadlessAppContext,
    window: WindowHandle<Shell>,
    recorder: Arc<StandIn>,
    props: Props,
    percent: u32,
}

impl Studio {
    /// A window of this size whose recorder has answered.
    fn open(width: f32, height: f32, clips: Vec<ClipMeta>) -> Self {
        Self::open_after(width, height, clips, |_, _| {})
    }

    /// The same after something was done to the recorder, or put on the shelf.
    fn open_after(
        width: f32,
        height: f32,
        clips: Vec<ClipMeta>,
        prepare: impl FnOnce(&StandIn, &Props),
    ) -> Self {
        let folder = target("pictures/clips");
        for (number, clip) in clips.iter().enumerate() {
            let file = folder.join(format!("{}.jpg", clip.id));
            if !file.exists() {
                thumbnail(&file, number);
            }
        }
        // One that cannot open windows would not bring fonts along either.
        let text = gpui_platform::current_platform(false).text_system();
        let mut cx = HeadlessAppContext::with_platform(text, Arc::new(Icons), || {
            Ok(Some(Box::new(Renderer::new()?)))
        });
        cx.update(bind_keys);
        let (recorder, told) = StandIn::new(clips);
        recorder.recorder().folder = folder;
        let props = Props::default();
        prepare(&recorder, &props);
        let world = props.world(&recorder);
        let window = cx
            .open_window(size(px(width), px(height)), |window, cx| {
                gpui::AppContext::new(cx, |cx| Shell::new(world, told, window, cx))
            })
            .unwrap();
        recorder.connect();
        cx.run_until_parked();
        Self { cx, window, recorder, props, percent: 0 }
    }

    /// Somebody is quiet, then speaks, then shouts. Nothing on the Settings page may
    /// move because of that. Only the real letters can tell: those of the other tests
    /// are far too wide.
    fn speak(&mut self) {
        let heights = [0.0, 0.3, 1.0].map(|peak| {
            let level = serde_json::json!({ "active": true, "peak": peak, "requires_rearm": [] });
            self.recorder.recorder().level = level;
            self.cx.advance_clock(Duration::from_millis(300));
            self.cx.run_until_parked();
            let shell = self.window.entity(&self.cx).unwrap();
            shell.read_with(&self.cx, |shell, cx| shell.settings().read(cx).height_of("mic_device"))
        });
        assert!(heights.iter().all(|height| *height == heights[0]), "{heights:?}");
    }

    /// What the video on the page says.
    fn say(&mut self, said: Said) {
        self.props.cinema.last().says(said);
        self.cx.run_until_parked();
    }

    fn send(&mut self, event: PlatformInput) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| window.dispatch_event(event, cx))
            .unwrap();
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &'static str) {
        for key in keys.split(' ') {
            let keystroke = Keystroke::parse(key).unwrap();
            let pressed = keystroke.clone();
            self.cx
                .update_window(self.window.into(), |_, window, cx| {
                    window.dispatch_keystroke(pressed, cx)
                })
                .unwrap();
            self.cx.run_until_parked();
            // A button waits for this.
            self.send(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
        }
    }

    fn point(&mut self, x: f32, y: f32) {
        let position = point(px(x), px(y));
        self.send(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
    }

    fn click(&mut self, x: f32, y: f32, button: MouseButton) {
        self.point(x, y);
        let position = point(px(x), px(y));
        let modifiers = Modifiers::default();
        self.send(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }));
        self.send(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            modifiers,
            click_count: 1,
        }));
    }

    /// The recorder in the memory deletes faster than anyone can look.
    fn pretend_to_delete(&mut self, how_far: &'static str) {
        self.window
            .update(&mut self.cx, |shell, window, cx| {
                let clips = shell.clips().clone();
                clips.update(cx, |clips, cx| clips.pretend_to_delete(how_far, window, cx));
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    /// One of the scales of Windows' display settings. The pointer leaves the
    /// window by that.
    fn scale(&mut self, percent: u32) {
        if std::mem::replace(&mut self.percent, percent) != percent {
            let factor = percent as f32 / 100.0;
            self.cx.simulate_window_scale_factor_change(self.window.into(), factor);
            self.cx.run_until_parked();
        }
    }

    /// Saves what the window shows.
    fn save(&mut self, name: &str, percent: u32) {
        self.scale(percent);
        let picture = self.cx.capture_screenshot(self.window.into()).unwrap();
        picture.save(target("pictures").join(format!("{name}-{percent}.png"))).unwrap();
    }
}

/// The middle of the card at this place of the first day.
fn card(place: usize) -> (f32, f32) {
    (32.0 + 284.0 * place as f32 + 132.0, 542.0)
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures() {
    let mut empty = Studio::open(1180.0, 760.0, Vec::new());
    empty.save("empty", 125);
    empty.recorder.disconnect();
    empty.save("lost", 100);

    let mut clips = Studio::open(1180.0, 760.0, sample_library());
    for percent in [100, 150, 125] {
        clips.save("clips", percent);
    }
    let (x, y) = card(1);
    clips.point(x, y);
    clips.save("hover", 125);
    clips.click(x + 110.0, y - 61.0, MouseButton::Left);
    clips.save("menu-under-button", 125);
    let (x, y) = card(2);
    clips.click(x, y, MouseButton::Right);
    clips.click(x, y, MouseButton::Right);
    clips.save("menu", 125);
    clips.keys("down down down enter");
    clips.save("rename", 125);
    clips.keys("escape delete");
    clips.save("question", 125);
    clips.keys("escape ctrl-a shift-left");
    let clip = r#"{ "cmd": "clip", "error": "There is no space left on the disk." }"#;
    clips.recorder.tell("error", serde_json::from_str(clip).unwrap());
    clips.cx.run_until_parked();
    clips.save("select", 125);
    clips.keys("delete");
    clips.pretend_to_delete("Deleting 3 of 21…");
    clips.save("deleting", 125);

    let mut clips = Studio::open(1180.0, 760.0, sample_library());
    clips.keys("end");
    clips.save("end", 125);
    clips.recorder.recorder().blind = true;
    clips.recorder.save(sample("20261220_135100"));
    clips.cx.run_until_parked();
    clips.cx.advance_clock(Duration::from_secs(1));
    clips.cx.run_until_parked();
    clips.keys("home");
    clips.save("trouble", 125);

    let mut small = Studio::open(880.0, 560.0, sample_library());
    small.save("small", 100);
    small.keys("right menu down down enter");
    small.save("small-rename", 100);
    small.keys("escape shift-right");
    small.save("small-select", 100);

    let mut plain = sample_library();
    plain.iter_mut().for_each(|clip| clip.favorite = false);
    let mut small = Studio::open(880.0, 560.0, plain);
    small.click(800.0, 368.0, MouseButton::Left);
    small.save("no-favourites", 100);
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures_of_the_page() {
    let mut page = Studio::open(1180.0, 760.0, sample_library());
    page.keys("right right right enter");
    for percent in [100, 150, 125] {
        page.save("page", percent);
    }
    page.say(Said::At { at: 2_300, seek: 0 });
    page.keys("i");
    page.say(Said::At { at: 10_400, seek: 0 });
    page.keys("o");
    page.say(Said::At { at: 5_700, seek: 0 });
    page.save("page-trim", 125);
    page.keys("down down");
    page.save("page-volume", 125);
    page.say(Said::At { at: 1_300, seek: 0 });
    page.keys("o space");
    page.cx.advance_clock(Duration::from_secs(2));
    page.save("page-wrong", 125);
    page.keys("delete");
    page.recorder.tell("error", serde_json::json!({ "cmd": "clip", "error": "disk full" }));
    page.cx.run_until_parked();
    page.save("page-question", 125);
    page.keys("escape tab tab tab tab tab tab");
    page.save("page-keyboard", 125);

    let mut broken = Studio::open(1180.0, 760.0, sample_library());
    broken.keys("enter");
    broken.say(Said::Failed("0xC00D36C4".to_string()));
    broken.save("page-broken", 125);

    let mut small = Studio::open(880.0, 560.0, sample_library());
    small.keys("right right right right enter");
    small.save("page-small", 100);
    small.keys("delete");
    small.save("page-small-question", 100);

    // 1920 by 1200 at 125 %.
    let mut full = Studio::open(1536.0, 960.0, sample_library());
    full.keys("enter");
    full.say(Said::At { at: 5_700, seek: 0 });
    full.save("page-large", 125);
    full.click(1159.0, 850.0, MouseButton::Left);
    full.save("full", 125);
    full.cx.advance_clock(Duration::from_secs(3));
    full.cx.run_until_parked();
    full.save("full-alone", 125);
}

/// One clip that Discord takes as it is, one that is too large for it, and one that is
/// there already.
fn to_share() -> Vec<ClipMeta> {
    let mut clips = sample_library();
    clips[0].bytes = 14_889_779;
    clips[1] = ClipMeta { bytes: 37_958_452, duration_ms: 20_900, ..clips[1].clone() };
    clips[2].shared = Some(shared());
    clips
}

fn with_a_channel(recorder: &StandIn, _: &Props) {
    recorder.recorder().share.channel = Some(Channel { name: "Trix clips".to_string() });
}

impl Studio {
    /// Presses Share on the page that is open.
    fn share(&mut self) {
        let update = |shell: &mut Shell, window: &mut gpui::Window, cx: &mut gpui::Context<_>| {
            shell.clips().clone().update(cx, |clips, cx| clips.press_share(window, cx));
        };
        self.window.update(&mut self.cx, update).unwrap();
        self.cx.run_until_parked();
    }

    /// Somebody stays on the page. Then the film begins, and it is known where the clip
    /// can be cut.
    fn stay(&mut self) {
        self.cx.advance_clock(Duration::from_secs(1));
        self.cx.run_until_parked();
    }

    /// The clip that was shared last has come this far.
    fn gets_to(&mut self, far: Far) {
        let id = self.recorder.recorder().share.jobs[0].clip_id.clone();
        self.recorder.gets_to(&id, far);
        self.cx.run_until_parked();
    }
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures_of_sharing() {
    let mut page = Studio::open_after(1180.0, 760.0, to_share(), with_a_channel);
    page.keys("right enter");
    page.save("share", 125);
    page.share();
    page.save("share-fits", 125);
    page.keys("tab enter");
    page.gets_to(Far::Sending { sent: 12_687_770, total: 20_237_517 });
    page.save("share-sending", 125);
    page.gets_to(Far::Shrinking { percent: 42 });
    page.save("share-shrinking", 125);
    let why = "Discord can’t be reached from this connection.".to_string();
    page.gets_to(Far::Failed { why });
    page.save("share-failed", 125);
    page.keys("right");
    page.stay();
    page.share();
    for percent in [100, 150, 125] {
        page.save("share-too-large", percent);
    }
    page.keys("tab tab enter");
    page.save("share-trim", 125);
    let (_, seek) = *page.props.cinema.last().seeks.last().unwrap();
    page.say(Said::At { at: 4_000, seek });
    page.keys("i");
    page.save("share-trim-too-large", 125);
    page.keys("escape right");
    page.stay();
    for percent in [100, 150, 125] {
        page.save("share-sent", percent);
    }
    page.keys("delete");
    page.save("share-sent-question", 125);
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures_of_sharing_in_a_small_window() {
    let mut small = Studio::open_after(880.0, 560.0, to_share(), with_a_channel);
    small.keys("right right enter");
    small.share();
    small.save("share-small-too-large", 100);
    small.keys("tab tab enter");
    small.save("share-small-trim", 100);
    small.keys("escape right");
    small.stay();
    small.save("share-small-sent", 100);
    small.keys("escape menu");
    small.save("share-small-menu", 100);

    let mut small = Studio::open_after(880.0, 560.0, to_share(), with_a_channel);
    small.click(SETTINGS.0, SETTINGS.1, MouseButton::Left);
    small.click(80.0, 330.0, MouseButton::Left);
    small.save("share-settings-small", 100);
}

/// From the first clip to the channel.
#[test]
#[ignore = "writes pictures to look at"]
fn pictures_of_setting_sharing_up() {
    let mut first = Studio::open(1180.0, 760.0, to_share());
    first.window.update(&mut first.cx, |_, window, _| window.activate_window()).unwrap();
    first.keys("right enter");
    first.share();
    first.save("share-no-channel", 125);
    first.keys("tab enter");
    first.save("share-settings-empty", 125);
    let address = "https://discord.com/api/webhooks/1234567890123456789/a-made-up-token";
    first.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(address.to_string())));
    first.keys("ctrl-v");
    first.save("share-settings-typed", 125);
    first.recorder.recorder().refuses =
        Some("Discord doesn’t know this webhook. Copy its URL again.");
    first.keys("enter");
    first.save("share-settings-refused", 125);
    first.recorder.recorder().refuses = None;
    first.keys("enter ctrl-v enter");
    first.save("share-settings", 125);
    first.keys("enter");
    first.save("share-settings-change", 125);
    first.keys("escape");
    let update = |shell: &mut Shell, _: &mut gpui::Window, cx: &mut gpui::Context<_>| {
        shell.settings().clone().update(cx, |page, cx| page.pretend_to_connect(cx));
    };
    first.window.update(&mut first.cx, update).unwrap();
    first.save("share-settings-checking", 125);
}

/// Screenshots, with their pictures in the folder.
fn with_shots(recorder: &StandIn, _: &Props) {
    let folder = target("pictures/clips/Screenshots");
    let shots = sample_shots();
    for (number, shot) in shots.iter().enumerate() {
        let small = folder.join(format!("{}.thumb.jpg", shot.id));
        if !small.exists() {
            thumbnail(&small, number + 3);
        }
        let large = folder.join(format!("{}.jpg", shot.id));
        if number < 2 && !large.exists() {
            picture(&large, (1920, 1200), number + 3);
        }
    }
    recorder.recorder().shots = shots;
}

/// The tabs.
const SHOTS: (f32, f32) = (168.0, 24.0);
const SETTINGS: (f32, f32) = (233.0, 24.0);

#[test]
#[ignore = "writes pictures to look at"]
fn pictures_of_shots() {
    let mut empty = Studio::open(1180.0, 760.0, Vec::new());
    empty.click(SHOTS.0, SHOTS.1, MouseButton::Left);
    empty.save("shots-empty", 125);

    let mut shots = Studio::open_after(1180.0, 760.0, sample_library(), with_shots);
    shots.click(SHOTS.0, SHOTS.1, MouseButton::Left);
    for percent in [100, 150, 125] {
        shots.save("shots", percent);
    }
    shots.point(450.0, 180.0);
    shots.save("shots-hover", 125);
    shots.click(450.0, 180.0, MouseButton::Right);
    shots.save("shots-menu", 125);
    shots.keys("escape enter");
    shots.cx.run_until_parked();
    shots.save("shot", 125);
    shots.keys("left delete");
    shots.cx.run_until_parked();
    shots.save("shot-question", 125);
    shots.keys("escape right right");
    shots.cx.run_until_parked();
    shots.save("shot-broken", 125);

    let mut small = Studio::open_after(880.0, 560.0, sample_library(), with_shots);
    small.click(SHOTS.0, SHOTS.1, MouseButton::Left);
    small.save("shots-small", 100);
    small.keys("right enter");
    small.cx.run_until_parked();
    small.save("shot-small", 100);
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures_of_settings() {
    let mut page = Studio::open_after(1180.0, 760.0, sample_library(), with_games);
    page.click(SETTINGS.0, SETTINGS.1, MouseButton::Left);
    page.cx.advance_clock(Duration::from_millis(300));
    page.cx.run_until_parked();
    for percent in [100, 150, 125] {
        page.save("settings", percent);
    }
    for number in 2..=6 {
        page.keys("pagedown");
        page.cx.advance_clock(Duration::from_millis(300));
        page.cx.run_until_parked();
        page.save(&format!("settings-{number}"), 125);
        if number == 2 {
            page.speak();
        }
    }

    let mut small = Studio::open(880.0, 560.0, sample_library());
    small.click(SETTINGS.0, SETTINGS.1, MouseButton::Left);
    small.save("settings-small", 100);
}

/// Three games on the list, and what else is open.
fn with_games(recorder: &StandIn, props: &Props) {
    recorder.recorder().games = sample_games();
    *props.desk.open.lock().unwrap() = vec![
        program("Discord.exe", "Discord"),
        program("FortniteClient-Win64-Shipping.exe", "Fortnite"),
        program("chrome.exe", "Google Chrome"),
        program("Spotify.exe", "Spotify"),
        program("steam.exe", "Steam"),
        program("Code.exe", "Visual Studio Code"),
    ];
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures_of_games() {
    let mut page = Studio::open_after(1180.0, 760.0, sample_library(), with_games);
    page.recorder.tell(
        "state_changed",
        serde_json::json!({ "state": "ready", "problem": null, "game": "Counter-Strike 2" }),
    );
    page.cx.run_until_parked();
    page.click(SETTINGS.0, SETTINGS.1, MouseButton::Left);
    page.click(90.0, 235.0, MouseButton::Left);
    for percent in [100, 150, 125] {
        page.save("games", percent);
    }
    page.point(600.0, 270.0);
    page.save("games-hover", 125);
    page.click(1064.0, 122.0, MouseButton::Left);
    page.point(900.0, 260.0);
    page.save("games-menu", 125);
    page.keys("escape");
    page.click(600.0, 206.0, MouseButton::Left);
    for percent in [100, 150, 125] {
        page.save("game", percent);
    }
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures_of_games_with_little_room() {
    let mut small = Studio::open_after(880.0, 560.0, sample_library(), with_games);
    small.click(SETTINGS.0, SETTINGS.1, MouseButton::Left);
    small.click(90.0, 235.0, MouseButton::Left);
    small.save("games-small", 100);
    small.click(500.0, 206.0, MouseButton::Left);
    small.save("game-small", 100);
    small.click(490.0, 122.0, MouseButton::Left);
    small.save("game-rename", 100);

    // Long names, and more than there is room for.
    let mut many = Studio::open_after(880.0, 560.0, sample_library(), |recorder, props| {
        let long = "The Elder Scrolls V: Skyrim Special Edition - Anniversary Upgrade, modded";
        let mut games = sample_games();
        games[0].name = long.to_string();
        let method = games[1].settings.clone();
        games[0].settings.extend(method);
        games[0].settings.insert("replay_seconds".to_string(), 600.into());
        games[0].settings.insert("system_volume".to_string(), 55.into());
        recorder.recorder().games = games;
        let open = (0..14).map(|number| program(&format!("{number}{long}.exe"), long));
        *props.desk.open.lock().unwrap() = open.collect();
    });
    many.click(SETTINGS.0, SETTINGS.1, MouseButton::Left);
    many.click(90.0, 235.0, MouseButton::Left);
    many.click(764.0, 127.0, MouseButton::Left);
    many.save("games-many", 100);
    many.keys("escape");
    many.click(500.0, 230.0, MouseButton::Left);
    many.save("game-long", 100);
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures_of_the_first_run() {
    let first = |recorder: &StandIn, _: &Props| {
        let mut recorder = recorder.recorder();
        recorder.set_up = false;
        recorder.state = "idle";
    };
    let mut run = Studio::open_after(1180.0, 760.0, Vec::new(), first);
    run.save("first-run-1", 125);
    run.click(790.0, 521.0, MouseButton::Left);
    run.save("first-run-2", 125);
    run.recorder.tell("hotkey_pressed", serde_json::json!({}));
    run.cx.run_until_parked();
    run.save("first-run-heard", 125);
    run.click(790.0, 521.0, MouseButton::Left);
    run.save("first-run-3", 125);

    let mut taken = Studio::open_after(880.0, 560.0, Vec::new(), |recorder, props| {
        first(recorder, props);
        recorder.recorder().bound = false;
    });
    taken.click(640.0, 421.0, MouseButton::Left);
    taken.save("first-run-taken", 100);

    let mut newer = Studio::open_after(1180.0, 760.0, sample_library(), |_, props| {
        *props.shelf.newest.lock().unwrap() = Some(updates::sample("2.1.0"));
    });
    newer.save("update", 125);
    *newer.props.shelf.closed.lock().unwrap() =
        Some("The download does not match the checksum that was published for it.".to_string());
    newer.click(1129.0, 72.0, MouseButton::Left);
    newer.save("update-failed", 125);
    let updating = newer.window.update(&mut newer.cx, |shell, _, _| shell.updating().clone());
    updating.unwrap().update(&mut newer.cx, |updating, cx| {
        let halfway = |updates: &mut updates::Updates| {
            updates.install();
            updates.progressed(UpdateState::Downloading { received: 42, total: 100 });
        };
        updating.pretend(halfway, cx);
    });
    newer.cx.run_until_parked();
    newer.save("update-busy", 125);
}
