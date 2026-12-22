//! The video of a clip with everything that belongs to playing and trimming it,
//! on the page of the clip and in fullscreen.
//!
//! What is to happen is decided by the model: [`Playback`], [`Trim`] and
//! [`Volume`]. This brings them what the user does. The other files in this
//! folder draw it and talk to the player.
//!
//! [`Volume`]: crate::model::volume::Volume

mod band;
mod film;
mod fullscreen;
mod screen;
mod speaker;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Context, EventEmitter, FocusHandle, RenderImage, SharedString, Task, Window,
};
use trix_proto::ClipMeta;

use super::thumbs::{self, Extent};
use crate::model::keys::OnPage;
use crate::model::playback::Playback;
use crate::model::toasts::Toast;
use crate::model::trim::Trim;
use crate::world::World;
use band::Band;
use film::Film;
use fullscreen::Full;
use speaker::Speaker;

/// Whoever steps to the next clip sooner than this is on the way to another one.
const HURRY: Duration = Duration::from_millis(250);

/// How long the keys have to rest before the video of such a clip is opened.
const REST: Duration = Duration::from_millis(200);

/// Of the sides of a video nobody knows anything about yet.
const USUAL: f32 = 16.0 / 9.0;

pub struct Stage {
    world: World,
    /// Has the keyboard while no control of the page does.
    page: FocusHandle,
    showing: Option<Showing>,
    /// How many videos there have been.
    films: u32,
    /// Stands where the video will be until that is there.
    picture: Option<Arc<RenderImage>>,
    reading: Option<Task<()>>,
    /// When a clip was put on last.
    put_on: Option<Instant>,
    /// The recorder is saving a trim.
    exporting: bool,
    band: Band,
    speaker: Speaker,
    full: Option<Full>,
}

/// The clip that is on it.
struct Showing {
    id: String,
    title: SharedString,
    file: PathBuf,
    /// Of the sides of its pictures.
    ratio: f32,
    playback: Playback,
    /// `None` if the library does not know how long the clip is.
    trim: Option<Trim>,
    film: Option<Film>,
    /// Waits for the keys to rest.
    opening: Option<Task<()>>,
    trouble: Option<Trouble>,
}

/// Why a clip cannot be played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trouble {
    Missing,
    Broken,
}

/// What others have to do for it.
pub enum StageEvent {
    /// Find out where this clip can be cut.
    FindKeyframes,
    /// Save this part of the clip as a clip of its own.
    Export {
        from: u64,
        to: u64,
    },
    ShowInFolder,
    Say(Toast),
}

impl EventEmitter<StageEvent> for Stage {}

impl Stage {
    pub fn new(
        world: World,
        page: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Nobody sees a minimised window, and the game behind it needs the graphics card.
        cx.observe_window_visibility(window, |stage, visibility, _, _| {
            if let Some(showing) = &mut stage.showing {
                showing.playback.hide(!visibility.is_visible());
                stage.follow();
            }
        })
        .detach();
        let speaker = Speaker::new(world.memory.volume(), cx);
        Self {
            world,
            page,
            showing: None,
            films: 0,
            picture: None,
            reading: None,
            put_on: None,
            exporting: false,
            band: Band::default(),
            speaker,
            full: None,
        }
    }

    // What the page tells it.

    /// Puts a clip on, which begins to play. If it is the one that is on already,
    /// only its title may have changed.
    pub fn show(
        &mut self,
        clip: &ClipMeta,
        file: PathBuf,
        picture: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(showing) = &mut self.showing
            && showing.id == clip.id
        {
            if *showing.title != *clip.title {
                showing.title = clip.title.clone().into();
                cx.notify();
            }
            return;
        }
        let now = cx.background_executor().now();
        let before = self.put_on.replace(now);
        let hurry = before.is_some_and(|before| now.duration_since(before) < HURRY);
        // Nobody holds on to a point of the clip before.
        self.band.let_go();
        self.showing = Some(Showing {
            id: clip.id.clone(),
            title: clip.title.clone().into(),
            file,
            ratio: ratio((clip.width, clip.height)).unwrap_or(USUAL),
            playback: Playback::new(clip.duration_ms, !window.visibility().is_visible()),
            trim: Trim::new(clip.duration_ms),
            film: None,
            opening: None,
            trouble: None,
        });
        self.read_picture(picture, window, cx);
        if hurry {
            self.open_later(window, cx);
        } else {
            self.open(window, cx);
        }
        cx.notify();
    }

    fn open_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rest = cx.background_executor().timer(REST);
        let opening = cx.spawn_in(window, async move |this, cx| {
            rest.await;
            let _ = this.update_in(cx, |stage, window, cx| stage.open(window, cx));
        });
        if let Some(showing) = &mut self.showing {
            showing.opening = Some(opening);
        }
    }

    /// The one of the clip before stays until it is there, or the page would
    /// flicker.
    fn read_picture(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // As large as the recorder has saved it.
        let size = Extent::new((1920.0, 1920.0), 1.0);
        let reading = cx.background_spawn(async move { thumbs::read(&file, size) });
        self.reading = Some(cx.spawn_in(window, async move |this, cx| {
            let picture = reading.await;
            let _ = this.update_in(cx, |stage, window, cx| stage.put_up(picture, window, cx));
        }));
    }

    fn put_up(
        &mut self,
        picture: Option<Arc<RenderImage>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = std::mem::replace(&mut self.picture, picture) {
            let _ = window.drop_image(old);
        }
        cx.notify();
    }

    /// What the recorder has said in the meantime.
    pub fn learn(&mut self, keyframes: &[u64], exporting: bool, cx: &mut Context<Self>) {
        self.exporting = exporting;
        let trim = self.showing.as_mut().and_then(|showing| showing.trim.as_mut());
        if let Some(trim) = trim.filter(|_| !keyframes.is_empty()) {
            trim.set_keyframes(keyframes.to_vec());
        }
        cx.notify();
    }

    /// The page is left. Nothing of the clip stays, and no file in use.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_fullscreen(window, cx);
        self.showing = None;
        self.reading = None;
        self.put_on = None;
        self.band.let_go();
        self.speaker.rest();
        self.put_up(None, window, cx);
    }

    // What the user does.

    /// A key of the page. The others are not its business.
    pub fn perform(&mut self, what: OnPage, cx: &mut Context<Self>) {
        match what {
            OnPage::PlayPause => self.toggle(cx),
            OnPage::Louder => self.turn(true, cx),
            OnPage::Quieter => self.turn(false, cx),
            OnPage::SetIn => self.set_point(Trim::set_from, cx),
            OnPage::SetOut => self.set_point(Trim::set_to, cx),
            OnPage::Export => self.export(cx),
            OnPage::Previous | OnPage::Next | OnPage::Delete | OnPage::Escape => {}
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if let Some(showing) = self.playable() {
            showing.playback.toggle();
            self.follow();
            cx.notify();
        }
    }

    /// Puts an end of the trim where the playhead is.
    fn set_point(&mut self, set: fn(&mut Trim, u64), cx: &mut Context<Self>) {
        if let Some(showing) = self.playable()
            && let Some(trim) = &mut showing.trim
        {
            set(trim, showing.playback.at());
            cx.notify();
        }
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let exporting = self.exporting;
        let Some(showing) = self.playable().filter(|_| !exporting) else { return };
        match &showing.trim {
            // What is wrong stands beside the button.
            Some(trim) if trim.wrong().is_some() => {}
            Some(trim) => cx.emit(StageEvent::Export { from: trim.from(), to: trim.to() }),
            None => {
                let why = "This clip has no duration to trim.";
                cx.emit(StageEvent::Say(Toast::problem(why)));
            }
        }
    }

    /// The clip, unless there is nothing to play.
    fn playable(&mut self) -> Option<&mut Showing> {
        self.showing.as_mut().filter(|showing| showing.trouble.is_none())
    }
}

impl Drop for Stage {
    /// The window is closed, maybe before the volume was written down.
    fn drop(&mut self) {
        if let Some(level) = self.speaker.unkept() {
            self.world.memory.keep_volume(level);
        }
    }
}

fn ratio((width, height): (u32, u32)) -> Option<f32> {
    (width > 0 && height > 0).then(|| width as f32 / height as f32)
}
