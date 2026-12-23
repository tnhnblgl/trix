//! The section about sharing: which Discord channel clips go to, and how large they may
//! be there.
//!
//! None of it is in the recorder's settings. What there is, and what can be done about
//! it, is known by [`Discord`](super::super::discord::Discord). The address of a channel
//! is as good as a password: it is shown while it is typed, and never again.

#[cfg(test)]
mod tests;

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, Role, SharedString, Stateful, Window, div,
    prelude::*, px,
};

use super::super::choices::{HEIGHT, segments};
use super::super::controls::{control, leave_keyboard, resting};
use super::super::icons::{self, icon};
use super::super::text_field::{TextField, TextFieldEvent};
use super::super::theme::*;
use super::row::{about, column, small, trouble};
use super::{BOOST, CHANNEL, Going, Settings};
use crate::model::settings::{Choice, Options, Section, choice};
use crate::model::sharing::Sharing;

const ADDRESS: &str = "Webhook URL";

/// Level 1 raises nothing.
const LEVELS: [Choice; 3] = [choice("0", "None"), choice("2", "2"), choice("3", "3")];

impl Settings {
    /// Somebody wants to share a clip, and here one says where it goes.
    pub fn show_sharing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_game(window, cx);
        self.going = Some(Going::To(Section::Sharing, false));
        let discord = self.discord.read(cx);
        if discord.usable() && discord.channel().is_none() {
            self.open_address(window, cx);
        }
        cx.notify();
    }

    fn open_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.discord.update(cx, |discord, cx| discord.change(Sharing::forget_refusal, cx));
        let field = cx.new(|cx| TextField::new(ADDRESS, "", window, cx));
        // Whether there is anything in it to connect with.
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&field, window, |settings, field, event, window, cx| {
            if settings.address.as_ref() != Some(field) {
                return;
            }
            match event {
                TextFieldEvent::Cancelled => drop(settings.close_address(window, cx)),
                TextFieldEvent::Finished if window.is_window_active() => {
                    settings.connect(window, cx);
                }
                // They are in Discord, to fetch the address.
                TextFieldEvent::Finished => {}
            }
        })
        .detach();
        self.address = Some(field);
        cx.notify();
    }

    /// What was typed.
    pub(super) fn close_address(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.address.take()?;
        let field = field.read(cx);
        let typed = field.text().to_string();
        // It may have ended because the keyboard is somewhere else already.
        if field.has_keyboard(window) {
            window.focus(&self.spots[CHANNEL].control, cx);
        }
        cx.notify();
        Some(typed)
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(address) = self.close_address(window, cx) {
            self.discord.update(cx, |discord, cx| {
                discord.perform(|sharing| sharing.connect(&address), cx);
            });
        }
    }

    pub(super) fn sharing(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![self.channel(cx).into_any_element(), self.boost_level(cx).into_any_element()]
    }

    fn channel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let refusal = self.discord.read(cx).refusal().map(str::to_string);
        let words = about(
            "Discord channel",
            "The clips you share are posted to this channel. In Discord, open the settings of \
             your server, then Integrations, Webhooks, New webhook, and copy its URL. Whoever \
             has it can post there: Trix keeps it encrypted and never shows it again.",
        );
        let words = words.children(refusal.map(trouble));
        self.frame(CHANNEL, words, column(self.address(cx)))
    }

    /// The channel there is, or a field for the address of one, with what can be done
    /// about it.
    fn address(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let discord = self.discord.read(cx);
        let (rests, checks) = (!discord.usable(), discord.is_connecting());
        let channel = discord.channel().map(|name| SharedString::from(name.to_string()));
        let focus = &self.spots[CHANNEL].control;
        let line = || div().flex().gap(px(6.0));

        if let Some(field) = &self.address {
            let there = framed(div()).bg(BACKGROUND).shadow(vec![ring(ACCENT, 1.0)]);
            let text = field.read(cx).text();
            let typed = !text.trim().is_empty();
            let hint = div().absolute().left(px(S3)).text_color(FAINT).child(ADDRESS);
            let hint = text.is_empty().then_some(hint);
            let press = cx.listener(|settings, _: &ClickEvent, window, cx| {
                settings.connect(window, cx);
            });
            let cancel = channel.is_some().then(|| {
                let press = cx.listener(|settings, _: &ClickEvent, window, cx| {
                    settings.close_address(window, cx);
                });
                small("keep-channel", "Cancel", false, press)
            });
            let connect = small("connect", "Connect", !typed, press);
            // The field would take a press on them for the end of it.
            let answers = leave_keyboard(line(), field.read(cx).focus());
            return vec![
                there.relative().child(field.clone()).children(hint).into_any_element(),
                answers.children(cancel).child(connect).into_any_element(),
            ];
        }
        let open = cx.listener(|settings, _: &ClickEvent, window, cx| {
            settings.open_address(window, cx);
        });
        let Some(name) = channel.filter(|_| !checks) else {
            let there = if checks {
                let there = div().id("channel").role(Role::Status).aria_label("Checking…");
                framed(there.track_focus(focus)).text_color(DIM).child("Checking…")
            } else if rests {
                framed(resting("webhook", Role::TextInput, ADDRESS)).child(ADDRESS)
            } else {
                let there = control("webhook", Role::TextInput, ADDRESS).track_focus(focus);
                let there = there.cursor_text().on_click(open);
                framed(there).text_color(FAINT).hover(|style| style.bg(WASH_HOVER)).child(ADDRESS)
            };
            let connect = small("connect", "Connect", true, |_, _, _| {});
            return vec![there.into_any_element(), line().child(connect).into_any_element()];
        };
        let says = SharedString::from(format!("{name}, connected"));
        let there = div().id("channel").role(Role::Status).aria_label(says);
        let there = framed(there)
            .debug_selector(|| "channel".to_string())
            .gap(px(S2))
            .when(rests, |there| there.opacity(0.5))
            .child(icon(icons::CHECK, 14.0, GOOD))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(div().text_size(px(12.5)).text_color(FAINT).child("Connected"));
        let remove = cx.listener(|settings, _: &ClickEvent, window, cx| {
            // The button goes.
            window.focus(&settings.spots[CHANNEL].control, cx);
            settings.discord.update(cx, |discord, cx| discord.perform(Sharing::disconnect, cx));
        });
        let change = small("change-channel", "Change…", rests, open).named("Change the channel");
        let remove = small("remove-channel", "Remove", rests, remove).named("Remove the channel");
        vec![
            there.into_any_element(),
            line().child(change.focus(focus)).child(remove).into_any_element(),
        ]
    }

    fn boost_level(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        const NAME: &str = "Server boost level";
        let discord = self.discord.read(cx);
        let (rests, level) = (!discord.usable(), discord.level());
        let options = Options::fixed(&LEVELS, &level.to_string());
        let discord = self.discord.downgrade();
        let choose = move |at: usize, _: &mut Window, cx: &mut gpui::App| {
            let level = LEVELS.get(at).and_then(|choice| choice.value.parse().ok());
            let Some(level) = level else { return };
            let _ = discord.update(cx, |discord, cx| {
                discord.perform(|sharing| sharing.set_level(level), cx);
            });
        };
        let words = about(
            NAME,
            "How large a clip may be depends on it: 20\u{a0}MB without a level, 50\u{a0}MB at \
             level 2, 100\u{a0}MB at level 3. Discord does not tell Trix, so it has to be set \
             here. Level 1 is the same as None.",
        );
        let control = segments(BOOST, NAME, &options, rests, choose);
        self.frame(BOOST, words, column(vec![control.into_any_element()]))
    }
}

/// The box around the channel, or around what is typed.
fn framed<E: Styled>(there: E) -> E {
    there
        .w_full()
        .h(px(HEIGHT))
        .px(px(S3))
        .rounded(px(RADIUS_PICTURE))
        .border_1()
        .border_color(EDGE)
        .flex()
        .items_center()
        .font_weight(FontWeight::NORMAL)
}
