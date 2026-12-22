//! Space plays a clip where it stands in the list, without sound and over and
//! over.
//!
//! The video lies over everything the window draws. So it only plays while
//! nothing else goes on, and whatever does, stops it.

use std::rc::Rc;

use futures::StreamExt as _;
use gpui::{Context, IntoElement, SharedString, Task, Window, canvas, prelude::*};

use super::super::gallery::Stand;
use super::Clips;
use crate::model::toasts::Toast;
use crate::video::{How, Said, Spot, Video};

pub(super) struct Preview {
    id: SharedString,
    video: Rc<dyn Video>,
    /// How the list stood. The video does not move along.
    list: Stand,
    _listening: Task<()>,
}

impl Clips {
    /// The clip has to be in sight, and selected.
    pub(super) fn toggle_preview(
        &mut self,
        id: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview.take().is_some_and(|preview| preview.id == id) {
            return cx.notify();
        }
        let file = self.library.file(&id, "mp4");
        let (video, mut said) = match (self.world.videos)(&file, How::Preview, window) {
            Ok(playing) => playing,
            Err(why) => return self.cannot_play(&id, &why, cx),
        };
        let listening = cx.spawn(async move |this, cx| {
            while let Some(said) = said.next().await {
                let _ = this.update(cx, |clips, cx| clips.preview_said(&said, cx));
            }
        });
        let list = self.gallery.stand();
        self.preview = Some(Preview { id, video, list, _listening: listening });
        cx.notify();
    }

    fn preview_said(&mut self, said: &Said, cx: &mut Context<Self>) {
        let Some(preview) = &self.preview else { return };
        match said {
            Said::Ready => preview.video.show(),
            Said::Failed(why) => {
                let id = preview.id.clone();
                self.stop_preview(cx);
                self.cannot_play(&id, why, cx);
            }
            Said::Opened { .. } | Said::At { .. } | Said::Ended { .. } => {}
        }
    }

    fn cannot_play(&self, id: &str, why: &str, cx: &mut Context<Self>) {
        tracing::warn!(clip = id, why, "a clip cannot be played");
        let Some(clip) = self.library.place_of(id).and_then(|place| self.library.clip(place))
        else {
            return;
        };
        let title = &clip.meta.title;
        let missing = !self.library.file(id, "mp4").exists();
        cx.emit(Toast::problem(if missing {
            format!("The video of “{title}” is missing from the clips folder.")
        } else {
            format!("“{title}” can't be played. The file may be damaged.")
        }));
    }

    pub fn stop_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview.take().is_some() {
            cx.notify();
        }
    }

    /// Stops it once anything has happened that would lie under it, or that moves
    /// the list away from under it.
    pub(super) fn watch_preview(&mut self) {
        let Some(preview) = &self.preview else { return };
        let place = self.library.place_of(&preview.id);
        let alone = place.is_some_and(|place| self.library.is_selected(place))
            && !self.library.is_selecting()
            && self.menu.is_none()
            && self.confirm.is_none()
            && !self.page;
        if !alone || !preview.list.is_still(self.gallery.stand()) {
            self.preview = None;
        }
    }

    /// Goes over the picture of this clip, if it is the one that is playing.
    pub(super) fn video_of(&self, id: &str, radius: f32) -> Option<impl IntoElement + use<>> {
        let preview = self.preview.as_ref().filter(|preview| preview.id == id)?;
        let video = Rc::clone(&preview.video);
        let place = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                video.place(Spot { bounds, radius, covered: 0.0 }, window.scale_factor());
            },
        );
        Some(place.absolute().inset_0())
    }
}
