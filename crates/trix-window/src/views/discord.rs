//! Sharing on Discord, for whoever shows something of it: the page of a clip, the menu
//! of one in the list, and the settings.

use std::ops::Deref;
use std::sync::Arc;

use gpui::{ClipboardItem, Context, EventEmitter, prelude::*};
use trix_proto::{Event, Shared};

use crate::clock::Clock;
use crate::link::Link;
use crate::model::sharing::{Ask, Order, Sharing};
use crate::model::toasts::Toast;
use crate::programs::Programs;
use crate::world::World;

pub struct Discord {
    link: Arc<dyn Link>,
    programs: Arc<dyn Programs>,
    clock: Clock,
    model: Sharing,
}

impl EventEmitter<Toast> for Discord {}

/// What there is to see is the model's to say.
impl Deref for Discord {
    type Target = Sharing;

    fn deref(&self) -> &Sharing {
        &self.model
    }
}

impl Discord {
    pub fn new(world: &World) -> Self {
        Self {
            link: Arc::clone(&world.link),
            programs: Arc::clone(&world.programs),
            clock: world.clock.clone(),
            model: Sharing::default(),
        }
    }

    pub fn connected(&mut self, cx: &mut Context<Self>) {
        self.perform(Sharing::connected, cx);
    }

    pub fn disconnected(&mut self, cx: &mut Context<Self>) {
        self.model.disconnected();
        cx.notify();
    }

    pub fn event(&mut self, event: &Event, cx: &mut Context<Self>) {
        if self.model.event(event) {
            cx.notify();
        }
    }

    /// For what the user has answered, or not.
    pub fn change(&mut self, what: impl FnOnce(&mut Sharing), cx: &mut Context<Self>) {
        what(&mut self.model);
        cx.notify();
    }

    /// For what the recorder has to do something about.
    pub fn perform(
        &mut self,
        what: impl FnOnce(&mut Sharing) -> Vec<Order>,
        cx: &mut Context<Self>,
    ) {
        for order in what(&mut self.model) {
            match order {
                Order::Say(toast) => cx.emit(toast),
                Order::Ask(ask) => self.ask(ask, cx),
                Order::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            }
        }
        cx.notify();
    }

    fn ask(&self, ask: Ask, cx: &mut Context<Self>) {
        let link = Arc::clone(&self.link);
        let (command, args) = ask.request();
        let answer = cx.background_spawn(async move { link.ask(command, args) });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |discord, cx| {
                let now = (discord.clock)();
                discord.perform(|sharing| sharing.answered(ask, answer, now), cx);
            });
        })
        .detach();
    }

    /// See [`Sharing::say`].
    pub fn say<'a>(
        &mut self,
        shown: Option<&str>,
        title: impl Fn(&str) -> Option<&'a str>,
        complete: bool,
    ) -> Vec<Toast> {
        self.model.say(shown, title, complete)
    }

    /// Shows a post where it was posted.
    pub fn show_post(&self, post: Shared, cx: &mut Context<Self>) {
        let programs = Arc::clone(&self.programs);
        let shown = cx.background_spawn(async move { programs.show_post(&post) });
        cx.spawn(async move |this, cx| {
            if let Err(why) = shown.await {
                let _ = this.update(cx, |_, cx| cx.emit(Toast::problem(why)));
            }
        })
        .detach();
    }
}
