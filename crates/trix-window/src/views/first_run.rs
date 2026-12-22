//! The first run: which screen, whether the hotkey gets through, and where the
//! clips go. Nothing is recorded before that is known.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, IntoElement, Render,
    Role, Stateful, Toggled, Window, div, prelude::*, px, relative,
};
use trix_proto::Event;

use super::choices::path_box;
use super::controls::{Button, key_of, reachable};
use super::hotkey_field::HotkeyField;
use super::icons::{self, icon};
use super::prefs::Prefs;
use super::theme::*;
use crate::link::Link;
use crate::model::first_run::{FirstRun, Heard, Step};
use crate::model::keys::OnChoice;
use crate::model::preferences::saving;
use crate::model::settings::{Config, Options, row_of, words};
use crate::model::toasts::Toast;
use crate::world::World;

const WIDTH: f32 = 520.0;

/// Of what stands between the question and the buttons, so that those are not
/// somewhere else at every step.
const ROOM: f32 = 104.0;

const GONE: &str = "The recorder stopped answering. Try again in a moment.";

pub struct SetUp {
    link: Arc<dyn Link>,
    prefs: Entity<Prefs>,
    run: FirstRun,
    hotkey: Option<Entity<HotkeyField>>,
    /// Of the button that goes on. Every step begins there.
    go_on: FocusHandle,
}

pub enum SetUpEvent {
    Say(Toast),
    /// Everything is saved.
    Done,
}

impl EventEmitter<SetUpEvent> for SetUp {}

impl SetUp {
    pub fn new(
        world: &World,
        prefs: Entity<Prefs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&prefs, |_, _, cx| cx.notify()).detach();
        prefs.update(cx, |prefs, cx| {
            prefs.set_first_run(true);
            prefs.opened(cx);
        });
        let hotkey = row_of("clip_hotkey").map(|row| {
            let (prefs, keyboard) = (prefs.clone(), world.keyboard.clone());
            cx.new(|cx| HotkeyField::new(prefs, keyboard, row, window, cx))
        });
        let go_on = cx.focus_handle().tab_stop(true);
        window.focus(&go_on, cx);
        Self { link: Arc::clone(&world.link), prefs, run: FirstRun::default(), hotkey, go_on }
    }

    /// Where the keyboard is while nobody has put it elsewhere.
    pub fn focus(&self) -> &FocusHandle {
        &self.go_on
    }

    /// The recorder is there again. It may have lost its screens meanwhile.
    pub fn connected(&mut self, cx: &mut Context<Self>) {
        self.prefs.update(cx, |prefs, cx| prefs.opened(cx));
    }

    pub fn event(&mut self, event: &Event, cx: &mut Context<Self>) {
        if event.event == "hotkey_pressed" {
            // The recorder is the only one to hear of it, also while another
            // combination is waited for.
            if let Some(hotkey) = &self.hotkey {
                hotkey.update(cx, |field, cx| field.stop(cx));
            }
            self.run.pressed(self.prefs.read(cx));
            cx.notify();
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run.back();
        window.focus(&self.go_on, cx);
        cx.notify();
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(settings) = self.run.next(self.prefs.read(cx)) {
            self.save(settings, cx);
        }
        window.focus(&self.go_on, cx);
        cx.notify();
    }

    fn save(&self, settings: Config, cx: &mut Context<Self>) {
        let link = Arc::clone(&self.link);
        let answer = cx.background_spawn(async move { link.ask("config.set", saving(settings)) });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |set_up, cx| {
                let why = match answer {
                    Some(Ok(_)) => return cx.emit(SetUpEvent::Done),
                    Some(Err(why)) => why,
                    None => GONE.to_string(),
                };
                set_up.run.not_saved();
                cx.emit(SetUpEvent::Say(Toast::problem(why)));
                cx.notify();
            });
        })
        .detach();
    }

    // What there is to see.

    fn screens(&self, cx: &mut Context<Self>) -> AnyElement {
        let prefs = self.prefs.read(cx);
        let options = Options::monitors(prefs.monitors(), self.run.screen(prefs));
        let (chosen, count) = (options.chosen, options.labels.len());
        let values = options.values;
        let choose = move |set_up: &mut Self, at: usize, cx: &mut Context<Self>| {
            let index = values.get(at).and_then(|value| value.as_ref()?.as_u64());
            if let Some(index) = index.and_then(|index| u32::try_from(index).ok()) {
                set_up.run.choose_screen(index);
                cx.notify();
            }
        };
        let screens: Vec<_> = options
            .labels
            .into_iter()
            .enumerate()
            .map(|(at, label)| {
                let (is_chosen, choose) = (chosen == Some(at), choose.clone());
                let name = label.clone();
                div()
                    .id(("screen", at))
                    .debug_selector(|| name)
                    .role(Role::RadioButton)
                    .aria_label(label.clone())
                    .aria_toggled(Toggled::from(is_chosen))
                    .aria_position_in_set(at + 1)
                    .aria_size_of_set(count)
                    .when(is_chosen, |screen| screen.aria_active_descendant())
                    .h(px(46.0))
                    .px(px(14.0))
                    .rounded(px(RADIUS_PICTURE))
                    .border_1()
                    .flex()
                    .items_center()
                    .gap(px(S3))
                    .cursor_pointer()
                    .map(|screen| {
                        if is_chosen {
                            screen.bg(ACCENT.at(0x1F)).border_color(ACCENT)
                        } else {
                            screen
                                .bg(RAISED)
                                .border_color(EDGE)
                                .hover(|style| style.bg(RAISED_HOVER))
                        }
                    })
                    .on_click(cx.listener(move |set_up, _, _, cx| choose(set_up, at, cx)))
                    .child(icon(icons::MONITOR, 18.0, if is_chosen { TEXT } else { DIM }))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .children(is_chosen.then(|| icon(icons::CHECK, 16.0, ACCENT)))
            })
            .collect();
        reachable("screens", Role::RadioGroup, "Screen")
            .rounded(px(RADIUS_PICTURE))
            .flex()
            .flex_col()
            .gap(px(S2))
            .on_key_down(cx.listener(move |set_up, event, _, cx| {
                if let Some(key) = OnChoice::of(key_of(event)) {
                    cx.stop_propagation();
                    choose(set_up, key.apply(chosen.unwrap_or_default(), count), cx);
                }
            }))
            .children(screens)
            .into_any_element()
    }

    /// The keys, and whether they get through.
    fn keys(&self, cx: &mut Context<Self>) -> AnyElement {
        let waiting = self.hotkey.as_ref().is_some_and(|field| field.read(cx).is_waiting());
        let (sign, color, says) = match self.run.heard(self.prefs.read(cx)) {
            Heard::Never(problem) => (Some((icons::ALERT, WARNING)), WARNING_TEXT, problem),
            Heard::Yes => (Some((icons::CHECK, ACCENT)), TEXT, "Trix received it.".to_string()),
            Heard::NotYet => {
                let says = "Waiting for a press. Click the keys above to pick a different \
                            combination.";
                (None, FAINT, says.to_string())
            }
        };
        let says = (!waiting).then(|| {
            div()
                .id("heard")
                .role(Role::Status)
                .aria_label(says.clone())
                .flex()
                .items_start()
                .gap(px(S2))
                .text_color(color)
                .children(
                    sign.map(|(path, color)| div().pt(px(1.0)).child(icon(path, 16.0, color))),
                )
                .child(div().flex_1().min_w_0().child(says))
        });
        let field = div().w(px(260.0)).children(self.hotkey.clone());
        div().flex().flex_col().gap(px(S3)).child(field).children(says).into_any_element()
    }

    fn folder(&self, cx: &mut Context<Self>) -> AnyElement {
        let prefs = self.prefs.read(cx);
        let folder = words(&prefs.shown(), "clip_dir_resolved").to_string();
        let choose = Button::new("choose-folder", "Choose…").named("Choose another folder");
        let choose = if prefs.usable() {
            choose.on_click(cx.listener(|set_up, _, window, cx| {
                set_up.prefs.update(cx, |prefs, cx| prefs.pick_folder(window, cx));
            }))
        } else {
            choose
        };
        let path = path_box("folder", folder.clone(), folder, false);
        let path = div().flex_1().min_w_0().child(path);
        div().flex().gap(px(S2)).child(path).child(choose).into_any_element()
    }

    /// The way back, and the way on.
    fn ways(&self, cx: &mut Context<Self>) -> Div {
        let step = self.run.step();
        let back = (step != Step::Screen).then(|| {
            let back = Button::new("step-back", "Back").large();
            back.on_click(cx.listener(|set_up, _, window, cx| set_up.back(window, cx)))
        });
        let (label, can) = match step {
            Step::Screen | Step::Hotkey => ("Next", true),
            Step::Folder if self.run.is_saving() => ("Saving…", false),
            Step::Folder => ("Finish", self.prefs.read(cx).usable()),
        };
        let next = Button::new("step-on", label).primary().large().focus(&self.go_on);
        let next = if can {
            next.on_click(cx.listener(|set_up, _, window, cx| set_up.next(window, cx)))
        } else {
            next
        };
        div().flex().items_center().gap(px(S2)).child(div().flex_1()).children(back).child(next)
    }

    /// How far it is.
    fn progress(&self) -> Stateful<Div> {
        let here = self.run.step();
        let progress = self.run.progress();
        let part = |step: Step| {
            let color = if step as usize <= here as usize { ACCENT } else { CHOSEN };
            div().w(px(26.0)).h(px(4.0)).rounded_full().bg(color)
        };
        div()
            .id("progress")
            .role(Role::Status)
            .aria_label(progress.clone())
            .flex()
            .items_center()
            .gap(px(S1))
            .child(div().mr(px(S1)).text_size(px(T_META)).text_color(FAINT).child(progress))
            .children(Step::ALL.map(part))
    }
}

impl Render for SetUp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.run.step();
        let title = div()
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(FAINT)
            .child("SET UP TRIX");
        let head = div().flex().items_center().justify_between();
        let head = head.child(title).child(self.progress());
        let question = div()
            .id("question")
            .role(Role::Heading)
            .aria_level(1)
            .aria_label(step.question())
            .font_family(display_font())
            .text_size(px(26.0))
            .line_height(relative(1.2))
            .font_weight(HEAVY)
            .child(step.question());
        let what = match step {
            Step::Screen => self.screens(cx),
            Step::Hotkey => self.keys(cx),
            Step::Folder => self.folder(cx),
        };
        let card = div()
            .id("set-up")
            .role(Role::Group)
            .aria_label("Set up Trix")
            .w(px(WIDTH))
            .p(px(28.0))
            .rounded(px(RADIUS_LARGE))
            .bg(SURFACE)
            .border_1()
            .border_color(LINE)
            .flex()
            .flex_col()
            .child(head)
            .child(div().mt(px(18.0)).child(question))
            .child(div().mt(px(6.0)).text_color(DIM).child(step.explains()))
            .child(div().mt(px(20.0)).min_h(px(ROOM)).child(what))
            .child(self.ways(cx).mt(px(20.0)));
        // Many screens are higher than a low window.
        div().id("screen").flex_1().min_h_0().overflow_y_scroll().child(
            div()
                .min_h_full()
                .py(px(S6))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(card),
        )
    }
}
