//! The settings, for whoever shows one or changes it: the Settings page, the
//! first run, and the screenshots, which name the hotkey that makes them.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{Context, EventEmitter, Window, prelude::*};
use serde_json::Value;
use trix_proto::Event;

use crate::dialogs::{Dialogs, Pick};
use crate::handle_of;
use crate::link::Link;
use crate::model::preferences::{Ask, Order, Preferences};
use crate::model::settings::words;
use crate::model::toasts::Toast;
use crate::world::World;

pub struct Prefs {
    link: Arc<dyn Link>,
    dialogs: Dialogs,
    model: Preferences,
    /// A dialog is open. It keeps the window from being clicked, but not from
    /// what was clicked before it came.
    picking: bool,
}

impl EventEmitter<Toast> for Prefs {}

/// What there is to see is the model's to say.
impl Deref for Prefs {
    type Target = Preferences;

    fn deref(&self) -> &Preferences {
        &self.model
    }
}

impl Prefs {
    pub fn new(world: &World) -> Self {
        let (link, dialogs) = (Arc::clone(&world.link), world.dialogs.clone());
        Self { link, dialogs, model: Preferences::default(), picking: false }
    }

    pub fn connected(&mut self, status: &Value, cx: &mut Context<Self>) {
        let orders = self.model.connected(status);
        self.after(orders, cx);
    }

    pub fn disconnected(&mut self, cx: &mut Context<Self>) {
        self.model.disconnected();
        cx.notify();
    }

    pub fn event(&mut self, event: &Event, cx: &mut Context<Self>) {
        let orders = self.model.event(event);
        self.after(orders, cx);
    }

    /// Somebody comes to see them.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        let orders = self.model.opened();
        self.after(orders, cx);
    }

    pub fn list_microphones(&mut self, cx: &mut Context<Self>) {
        let orders = self.model.list_microphones();
        self.after(orders, cx);
    }

    pub fn test_sound(&mut self, cx: &mut Context<Self>) {
        let orders = self.model.test_sound();
        self.after(orders, cx);
    }

    pub fn set(&mut self, key: &str, value: impl Into<Value>, cx: &mut Context<Self>) {
        let orders = self.model.set(key, value);
        self.after(orders, cx);
    }

    /// The first run says itself what became of a hotkey.
    pub fn set_first_run(&mut self, is: bool) {
        self.model.first_run = is;
    }

    fn after(&mut self, orders: Vec<Order>, cx: &mut Context<Self>) {
        for order in orders {
            match order {
                Order::Say(toast) => cx.emit(toast),
                Order::Ask(ask) => self.ask(ask, cx),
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
            let _ = this.update(cx, |prefs, cx| {
                let orders = prefs.model.answered(&ask, answer);
                prefs.after(orders, cx);
            });
        })
        .detach();
    }

    /// Has the user pick another folder for the clips.
    pub fn pick_folder(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = PathBuf::from(words(&self.model.shown(), "clip_dir_resolved"));
        self.pick("clip_dir", Pick::ClipsFolder(now), window, cx);
    }

    /// Has the user pick a sound of their own.
    pub fn pick_sound(&mut self, window: &Window, cx: &mut Context<Self>) {
        let shown = self.model.shown();
        let beside = Path::new(words(&shown, "clip_sound_path")).parent();
        let beside = beside.map(Path::to_path_buf).unwrap_or_default();
        self.pick("clip_sound_path", Pick::ClipSound(beside), window, cx);
    }

    fn pick(&mut self, key: &'static str, what: Pick, window: &Window, cx: &mut Context<Self>) {
        if self.picking || !self.model.usable() {
            return;
        }
        self.picking = true;
        let picked = (self.dialogs)(what, handle_of(window));
        cx.spawn(async move |this, cx| {
            let picked = picked.await;
            let _ = this.update(cx, |prefs, cx| {
                prefs.picking = false;
                match picked {
                    Ok(Ok(Some(path))) => prefs.set(key, path, cx),
                    Ok(Err(why)) => cx.emit(Toast::problem(why)),
                    Ok(Ok(None)) | Err(_) => {}
                }
            });
        })
        .detach();
    }
}
