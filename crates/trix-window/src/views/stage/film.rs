//! What the stage and the player tell each other.

use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::oneshot;
use futures::future::select;
use gpui::{Context, Task, Window};

use super::{Stage, StageEvent, Trouble, ratio};
use crate::video::{How, Said, Video};

/// How long Windows may take to let go of a file.
const PATIENCE: Duration = Duration::from_secs(2);

/// A clip that is being played.
pub(super) struct Film {
    /// What one says that is gone already is not heard any more.
    number: u32,
    pub video: Rc<dyn Video>,
    told: Told,
    listening: Task<()>,
    /// Comes once nobody holds the file any more.
    free: oneshot::Receiver<()>,
}

/// What the player was told last.
struct Told {
    runs: bool,
    seeks: u32,
    volume: u8,
}

impl Stage {
    pub(super) fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(showing) = &mut self.showing else { return };
        showing.opening = None;
        if showing.playback.is_hidden() {
            showing.away = true;
            return;
        }
        let volume = self.speaker.volume.heard();
        let playing = (self.world.videos)(&showing.file, How::Page { volume }, window);
        let (video, mut said) = match playing {
            Ok(playing) => playing,
            Err(why) => return self.cannot_play(&why, cx),
        };
        self.films += 1;
        let number = self.films;
        let (let_go, free) = oneshot::channel();
        let listening = cx.spawn(async move |this, cx| {
            while let Some(said) = said.next().await {
                let _ = this.update(cx, |stage, cx| stage.hear(number, said, cx));
            }
            let _ = let_go.send(());
        });
        // It plays by itself.
        let told = Told { runs: true, seeks: 0, volume };
        showing.film = Some(Film { number, video, told, listening, free });
        // Not sooner: whoever holds an arrow key down passes many clips.
        if showing.trim.as_ref().is_some_and(|trim| !trim.knows_keyframes()) {
            cx.emit(StageEvent::FindKeyframes);
        }
        self.follow();
    }

    /// Tells the player what has changed. Comes after whatever may have.
    pub(super) fn follow(&mut self) {
        let Some(showing) = &mut self.showing else { return };
        let (Some(film), playback) = (&mut showing.film, &showing.playback) else { return };
        let Film { video, told, .. } = film;
        let volume = self.speaker.volume.heard();
        if std::mem::replace(&mut told.volume, volume) != volume {
            video.volume(volume);
        }
        // Before it plays on, so that it does not start from the old place.
        if std::mem::replace(&mut told.seeks, playback.seeks()) != playback.seeks() {
            video.seek(playback.at(), playback.seeks());
        }
        if std::mem::replace(&mut told.runs, playback.runs()) != playback.runs() {
            if playback.runs() { video.play() } else { video.pause() }
        }
    }

    fn hear(&mut self, number: u32, said: Said, cx: &mut Context<Self>) {
        let Some(showing) = &mut self.showing else { return };
        let Some(film) = showing.film.as_mut().filter(|film| film.number == number) else { return };
        match said {
            Said::Opened { length, size } => {
                showing.playback.opened(length);
                showing.ratio = ratio(size).unwrap_or(showing.ratio);
                cx.notify();
            }
            Said::Ready => film.video.show(),
            // It says so more often than the page looks any different by it.
            Said::At { at, seek } => {
                if showing.playback.reached(at, seek) && self.has_moved() {
                    cx.notify();
                }
            }
            Said::Ended { seek } => {
                film.told.runs = false;
                showing.playback.ended(seek);
                self.follow();
                cx.notify();
            }
            Said::Failed(why) => self.cannot_play(&why, cx),
        }
    }

    fn cannot_play(&mut self, why: &str, cx: &mut Context<Self>) {
        let Some(showing) = &mut self.showing else { return };
        tracing::warn!(clip = showing.id, why, "a clip cannot be played");
        showing.film = None;
        showing.playback.stop();
        let there = showing.file.exists();
        showing.trouble = Some(if there { Trouble::Broken } else { Trouble::Missing });
        self.band.let_go();
        cx.notify();
    }

    /// Nobody sees a minimised window. Its video would go on using forty megabytes, a
    /// thread or two and part of the graphics card, all of which the game needs that it
    /// made room for. So it is not only paused.
    pub(super) fn go_away(&mut self) {
        let Some(showing) = &mut self.showing else { return };
        showing.playback.hide(true);
        let was_to_come = showing.opening.take().is_some();
        showing.away |= showing.film.take().is_some() || was_to_come;
    }

    /// The window is back, and the video goes on where it was.
    pub(super) fn come_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(showing) = &mut self.showing else { return };
        showing.playback.hide(false);
        if std::mem::take(&mut showing.away) {
            self.take_up(window, cx);
        }
    }

    /// Stops the video, because its file is to be deleted. Windows would refuse to
    /// as long as somebody holds it, and that is over when this is.
    pub fn let_go(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some(showing) = &mut self.showing else { return Task::ready(()) };
        showing.opening = None;
        showing.away = false;
        let Some(Film { video, listening, free, .. }) = showing.film.take() else {
            return Task::ready(());
        };
        drop(video);
        cx.notify();
        let patience = cx.background_executor().timer(PATIENCE);
        cx.spawn(async move |_, _| {
            select(free, patience).await;
            drop(listening);
        })
    }

    /// It goes on where it was: the clip has not been deleted after all, or it can be
    /// seen again.
    pub fn take_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(showing) = &mut self.showing else { return };
        if showing.film.is_none() && showing.opening.is_none() && showing.trouble.is_none() {
            showing.playback.seek(showing.playback.at());
            self.open(window, cx);
            cx.notify();
        }
    }
}
