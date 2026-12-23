//! The page of one clip: the stage with its video, and beside it what is known
//! about the clip.
//!
//! It always shows the selected clip. So it goes on with the next one when that is
//! deleted, and back in the list the clip that was seen last is selected.

#[cfg(test)]
mod tests;

use gpui::{
    AnyElement, App, Context, Div, Entity, IntoElement, KeyDownEvent, Role, Window, div,
    prelude::*, px,
};

use super::super::controls::{key_of, leave_keyboard};
use super::super::gallery::SIDE;
use super::super::pager::{self, Names};
use super::super::stage::{Stage, StageEvent};
use super::super::theme::*;
use super::super::toasts::Corner;
use super::{Clips, details};
use crate::model::keys::OnPage;

const BELOW: f32 = 24.0;

const NAMES: Names = Names {
    list: "Clips",
    back: "Back to the clips",
    one: "Clip",
    previous: "Previous clip",
    next: "Next clip",
};

impl Clips {
    pub(super) fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.library.place_of(id) {
            self.library.select(place);
            self.page = true;
            window.focus(&self.page_focus, cx);
            self.after(Vec::new(), window, cx);
        }
    }

    /// Back to the list, where it was left.
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page {
            self.close_page(window, cx);
            self.reveal(window);
            window.focus(&self.gallery.focus, cx);
        }
    }

    /// Something else comes in its place.
    pub fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.page) {
            self.stage.update(cx, |stage, cx| stage.close(window, cx));
            self.renaming = None;
            self.library.keep();
            self.follow_question(window, cx);
            self.follow_sharing(window, cx);
            cx.notify();
        }
    }

    /// Only the video is there, on the whole screen.
    pub fn is_full(&self, cx: &App) -> bool {
        self.page && self.stage.read(cx).is_full()
    }

    /// Brings the page in line with the clips.
    pub(super) fn follow_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.page {
            return;
        }
        let library = &self.library;
        let Some(clip) = library.clip(library.selected()).map(|clip| &clip.meta) else {
            return self.back(window, cx);
        };
        self.stage.update(cx, |stage, cx| {
            let (file, picture) = (library.file(&clip.id, "mp4"), library.file(&clip.id, "jpg"));
            stage.show(clip, file, picture, window, cx);
            stage.learn(library.cuts(&clip.id), library.is_exporting(), cx);
            if library.question().is_none() {
                // It may have let go of a file that is still there.
                stage.take_up(window, cx);
            }
        });
    }

    /// What the stage cannot do by itself.
    pub(super) fn stage_wants(
        &mut self,
        _: &Entity<Stage>,
        event: &StageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clip = self.library.clip(self.library.selected()).filter(|_| self.page);
        let Some(id) = clip.map(|clip| clip.meta.id.clone()) else { return };
        let orders = match event {
            StageEvent::FindKeyframes => self.library.find_keyframes(&id),
            StageEvent::Export { from, to } => self.library.export(&id, *from, *to),
            StageEvent::Send(part) => return self.send(false, Some(*part), cx),
            StageEvent::KeepToOneself => return self.stop_sharing(cx),
            StageEvent::ShowInFolder => self.library.reveal(&id),
            StageEvent::Say(toast) => return cx.emit(toast.clone()),
        };
        self.after(orders, window, cx);
    }

    /// A key no control of the page wanted.
    pub(super) fn page_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // In fullscreen every key brings the controls back.
        self.stage.update(cx, |stage, cx| stage.wake(window, cx));
        let Some(what) = OnPage::of(key_of(event)) else { return };
        cx.stop_propagation();
        if event.is_held && !what.repeats() {
            return;
        }
        match what {
            OnPage::Previous => self.step(false, window, cx),
            OnPage::Next => self.step(true, window, cx),
            OnPage::Delete => self.ask_to_delete_this(window, cx),
            OnPage::Escape => {
                let left = self.stage.update(cx, |stage, cx| stage.leave_fullscreen(window, cx));
                if !left && self.discord.read(cx).asks_about().is_some() {
                    // No part of it is to be sent after all.
                    self.stop_sharing(cx);
                } else if !left {
                    self.back(window, cx);
                }
            }
            _ => self.stage.update(cx, |stage, cx| stage.perform(what, cx)),
        }
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.library.step(forward);
        self.after(Vec::new(), window, cx);
    }

    /// The question stands in the panel, and in fullscreen there is none.
    pub(super) fn ask_to_delete_this(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stage.update(cx, |stage, cx| stage.leave_fullscreen(window, cx));
        self.library.ask_to_delete(self.library.selected());
        self.after(Vec::new(), window, cx);
    }

    /// The answer was yes. Windows does not delete a file that is being played.
    pub(super) fn delete_this(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(confirm) = &self.confirm {
            confirm.update(cx, |confirm, cx| confirm.set_busy("Deleting…", window, cx));
        }
        let free = self.stage.update(cx, |stage, cx| stage.let_go(cx));
        cx.spawn_in(window, async move |this, cx| {
            free.await;
            let _ = this.update_in(cx, |clips, window, cx| {
                let orders = clips.library.delete();
                clips.after(orders, window, cx);
            });
        })
        .detach();
    }

    /// Where messages stand on this screen. On the page that is the panel: over the
    /// video nobody would see them.
    pub fn corner(&self) -> Corner {
        if self.page {
            Corner { right: SIDE, below: BELOW, width: details::WIDTH }
        } else {
            Corner::above(self.covered())
        }
    }

    pub(super) fn page(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let clip = self.library.clip(self.library.selected()).filter(|_| self.page)?;
        let page = div()
            .id("page")
            .role(Role::Group)
            .aria_label(clip.meta.title.clone())
            .track_focus(&self.page_focus)
            .size_full()
            .min_h_0()
            .flex();
        if self.is_full(cx) {
            return Some(page.child(self.stage.clone()).into_any_element());
        }
        let columns = div()
            .flex_1()
            .min_h_0()
            .flex()
            .gap(px(28.0))
            .child(self.stage.clone())
            .child(self.details(clip, cx));
        let page = page.flex_col().gap(px(14.0)).px(px(SIDE)).pt(px(S4)).pb(px(BELOW));
        Some(page.child(self.head(cx)).child(columns).into_any_element())
    }

    /// The way back, and to the clips beside this one.
    fn head(&self, cx: &mut Context<Self>) -> Div {
        let at @ (place, count) = (self.library.selected(), self.library.len());
        let back = cx.listener(|clips, _, window, cx| clips.back(window, cx));
        let step = |forward| {
            let step = cx.listener(move |clips, _, window, cx| clips.step(forward, window, cx));
            pager::step(&NAMES, forward, at, step)
        };
        let (previous, next) = (step(false), step(true));
        leave_keyboard(pager::head(), &self.page_focus)
            .child(pager::back(NAMES.list, NAMES.back, back))
            .child(div().flex_1())
            .child(pager::position(&NAMES, place, count))
            .child(previous)
            .child(next)
    }
}
