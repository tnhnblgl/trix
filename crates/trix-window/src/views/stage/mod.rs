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
use trix_proto::share::Part;

use super::thumbs::{self, Extent};
use crate::model::keys::OnPage;
use crate::model::playback::Playback;
use crate::model::toasts::Toast;
use crate::model::trim::{Cut, Trim};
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
    /// While the user chooses which part of the clip to send, `trim` is that part.
    choosing: Option<Choosing>,
    film: Option<Film>,
    /// Waits for the keys to rest.
    opening: Option<Task<()>>,
    /// It has no film because nobody can see the window.
    away: bool,
    trouble: Option<Trouble>,
}

/// The user is choosing which part of the clip to send to Discord.
struct Choosing {
    /// The largest file Discord takes.
    limit: u64,
    /// The trim that was there before. It comes back afterwards.
    own: Option<Trim>,
    /// Where the part begins and ends that was selected for them. As long as they have
    /// not moved it, a better one can take its place.
    suggested: Option<(u64, u64)>,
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
    /// Send this part of it to Discord.
    Send(Part),
    /// Do not send a part of it after all.
    KeepToOneself,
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
        cx.observe_window_visibility(window, |stage, visibility, window, cx| {
            if visibility.is_visible() { stage.come_back(window, cx) } else { stage.go_away() }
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
            trim: Trim::new(clip.duration_ms, clip.bytes),
            choosing: None,
            film: None,
            opening: None,
            away: false,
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
    pub fn learn(&mut self, cuts: &[Cut], exporting: bool, cx: &mut Context<Self>) {
        self.exporting = exporting;
        if let Some(showing) = self.showing.as_mut().filter(|_| !cuts.is_empty()) {
            showing.learn(cuts);
            self.follow();
        }
        cx.notify();
    }

    /// Whether there is a video, as far as anybody knows.
    pub fn can_play(&self) -> bool {
        self.showing.as_ref().is_some_and(|showing| showing.trouble.is_none())
    }

    /// The user chooses which part of the clip to send. Nothing larger than `limit` can
    /// be. `None` once they do not choose any more.
    pub fn choose_part(&mut self, limit: Option<u64>, cx: &mut Context<Self>) {
        let Some(showing) = &mut self.showing else { return };
        match (limit, showing.choosing.take()) {
            (Some(limit), None) => {
                let own = showing.trim.clone();
                showing.choosing = Some(Choosing { limit, own, suggested: None });
                showing.suggest();
            }
            (None, Some(choosing)) => showing.trim = choosing.own,
            (_, choosing) => return showing.choosing = choosing,
        }
        // Nobody holds on to an end that has jumped away.
        self.band.let_go();
        self.follow();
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
        if showing.choosing.is_some() {
            return;
        }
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

impl Showing {
    /// Where the clip can be cut. That never changes.
    fn learn(&mut self, cuts: &[Cut]) {
        let Some(trim) = self.trim.as_mut().filter(|trim| !trim.knows_cuts()) else { return };
        let ends = (trim.from(), trim.to());
        trim.set_cuts(cuts.to_vec());
        if let Some(choosing) = &mut self.choosing {
            if let Some(own) = &mut choosing.own {
                own.set_cuts(cuts.to_vec());
            }
            if choosing.suggested == Some(ends) {
                self.suggest();
            }
        }
    }

    /// Selects the last part of the clip that is small enough, and goes to where that
    /// begins.
    fn suggest(&mut self) {
        let (Some(choosing), Some(trim)) = (&mut self.choosing, &mut self.trim) else { return };
        let Some(part) = trim.last_part(choosing.limit) else { return };
        choosing.suggested = Some((part.from(), part.to()));
        self.playback.seek(part.from());
        *trim = part;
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
