//! The newer Trix, if there is one: looking for it, installing it, and the line
//! under the title bar that offers it.

use std::ops::Deref;
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, Context, Div, Entity, EventEmitter, FontWeight, Role, Stateful, div, prelude::*, px,
    relative,
};
use trix_client::update::Release;

use super::controls::Button;
use super::icons::{self, icon};
use super::theme::*;
use crate::model::settings::Config;
use crate::model::toasts::Toast;
use crate::model::updates::{Line, Order, Updates};
use crate::updater::Updater;

pub struct Updating {
    updater: Arc<dyn Updater>,
    model: Updates,
}

pub enum UpdatingEvent {
    Say(Toast),
    /// The new one waits for this window to go.
    Close,
}

impl EventEmitter<UpdatingEvent> for Updating {}

/// What there is to see is the model's to say.
impl Deref for Updating {
    type Target = Updates;

    fn deref(&self) -> &Updates {
        &self.model
    }
}

impl Updating {
    pub fn new(updater: Arc<dyn Updater>) -> Self {
        Self { updater, model: Updates::default() }
    }

    pub fn settings_known(&mut self, config: &Config, cx: &mut Context<Self>) {
        let orders = self.model.settings_known(config);
        self.after(orders, cx);
    }

    pub fn check_now(&mut self, cx: &mut Context<Self>) {
        let orders = self.model.check_now();
        self.after(orders, cx);
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let orders = self.model.install();
        self.after(orders, cx);
    }

    fn read_notes(&mut self, cx: &mut Context<Self>) {
        let orders = self.model.read_notes();
        self.after(orders, cx);
    }

    fn by_hand(&mut self, cx: &mut Context<Self>) {
        let orders = self.model.by_hand();
        self.after(orders, cx);
    }

    fn after(&mut self, orders: Vec<Order>, cx: &mut Context<Self>) {
        if orders.is_empty() {
            return;
        }
        for order in orders {
            match order {
                Order::Look => self.look(cx),
                Order::Install(release) => self.bring(release, cx),
                Order::Open(page) => self.open(page, cx),
                Order::Say(toast) => cx.emit(UpdatingEvent::Say(toast)),
                Order::Close => cx.emit(UpdatingEvent::Close),
            }
        }
        cx.notify();
    }

    fn look(&self, cx: &mut Context<Self>) {
        let updater = Arc::clone(&self.updater);
        let found = cx.background_spawn(async move { updater.look() });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |updating, cx| {
                let orders = updating.model.looked(found);
                updating.after(orders, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn bring(&self, release: Release, cx: &mut Context<Self>) {
        let updater = Arc::clone(&self.updater);
        let (tell, mut told) = mpsc::unbounded();
        let work = cx.background_spawn(async move {
            updater.install(&release, &|state| {
                let _ = tell.unbounded_send(state);
            })
        });
        cx.spawn(async move |this, cx| {
            while let Some(state) = told.next().await {
                let _ = this.update(cx, |updating, cx| {
                    updating.model.progressed(state);
                    cx.notify();
                });
            }
            let result = work.await;
            let _ = this.update(cx, |updating, cx| {
                let orders = updating.model.installed(result);
                updating.after(orders, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn open(&self, page: String, cx: &mut Context<Self>) {
        let updater = Arc::clone(&self.updater);
        let opened = cx.background_spawn(async move { updater.open(&page) });
        cx.spawn(async move |this, cx| {
            if let Err(why) = opened.await {
                let _ = this.update(cx, |_, cx| {
                    cx.emit(UpdatingEvent::Say(Toast::problem(why)));
                });
            }
        })
        .detach();
    }

    /// How far a download is, without one. For whoever wants to look at it.
    #[cfg(test)]
    pub fn pretend(&mut self, how: impl FnOnce(&mut Updates), cx: &mut Context<Self>) {
        how(&mut self.model);
        cx.notify();
    }
}

/// `None` while there is nothing to say, which is nearly always.
pub fn update_line(updating: &Entity<Updating>, cx: &App) -> Option<Stateful<Div>> {
    let line = updating.read(cx).line()?;
    let on = |what: fn(&mut Updating, &mut Context<Updating>)| {
        let updating = updating.downgrade();
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            let _ = updating.update(cx, what);
        }
    };
    let (busy, failed) = (matches!(line, Line::Busy { .. }), matches!(line, Line::Failed { .. }));
    let (color, says, detail, part) = match line {
        Line::Offer { version } => {
            // Trix records all the time, so whoever is waiting for something should know.
            let costs = "Updating pauses recording for a few seconds.".to_string();
            (ACCENT, format!("Trix {version} is available."), Some(costs), None)
        }
        Line::Busy { says, part } => (ACCENT, says, None, part),
        Line::Failed { why } => {
            (WARNING, "Trix could not be updated.".to_string(), Some(why), None)
        }
    };
    let spoken = match &detail {
        Some(detail) => format!("{says} {detail}"),
        None => says.clone(),
    };
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        // Why it failed can be long, and has a line of its own.
        .map(|words| if failed { words.flex_col() } else { words.flex_wrap().gap_x(px(S2)) })
        .child(div().font_weight(FontWeight::SEMIBOLD).child(says))
        .children(detail.map(|detail| div().text_color(DIM).child(detail)));
    let row = div()
        .id("update")
        .role(if failed { Role::Alert } else { Role::Status })
        .aria_label(spoken)
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(S3))
        .px(px(S4))
        .py(px(S2))
        .min_h(px(44.0))
        .bg(color.at(0x1F))
        .border_b_1()
        .border_color(color.at(0x40))
        .child(icon(if failed { icons::ALERT } else { icons::DOWNLOAD }, 16.0, color))
        .child(words);
    // Downloaded so far, along the lower edge.
    let progress = part.map(|part| {
        let done = div().h_full().w(relative(part)).bg(ACCENT);
        div().absolute().left_0().bottom_0().w_full().h(px(2.0)).child(done)
    });
    Some(match (busy, failed) {
        (true, _) => row.children(progress),
        (_, true) => row
            .child(
                Button::new("by-hand", "Download it by hand")
                    .small()
                    .on_click(on(Updating::by_hand)),
            )
            .child(Button::new("again", "Try again").small().on_click(on(Updating::install))),
        _ => row
            .child(
                Button::new("notes", "What's new")
                    .quiet()
                    .small()
                    .on_click(on(Updating::read_notes)),
            )
            .child(
                Button::new("install", "Update").small().primary().on_click(on(Updating::install)),
            ),
    })
}
