//! The window itself: the frame around every screen, and the place where the
//! rules about the recorder meet the world.
//!
//! Whatever happens ends up in [`Shell::on`]. The model answers with an order,
//! the shell carries it out, and the result comes back the same way. Everything
//! that waits for the recorder waits on another thread.

use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, IntoElement, KeyBinding, KeyDownEvent, Render,
    Task, Window, actions, div, prelude::*, px, relative,
};
use serde_json::{Map, Value};
use trix_client::daemon::Notice;

use super::clips::{Clips, SetUpSharing};
use super::diagnostics;
use super::discord::Discord;
use super::first_run::{SetUp, SetUpEvent};
use super::prefs::Prefs;
use super::problem_bar::problem_bar;
use super::settings::Settings;
use super::shots::Screenshots;
use super::stopped::stopped;
use super::theme::*;
use super::title_bar::title_bar;
use super::toasts::{Corner, toasts};
use super::updating::{Updating, UpdatingEvent, update_line};
use crate::dialogs::Pick;
use crate::handle_of;
use crate::link::Link;
use crate::model::recorder::{Input, Me, Order, Outcome, Recorder};
use crate::model::settings::words;
use crate::model::toasts::{Toast, Toasts, complaint};
use crate::world::World;

actions!(trix, [NextControl, PreviousControl]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NextControl, None),
        KeyBinding::new("shift-tab", PreviousControl, None),
    ]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Clips,
    Shots,
    Settings,
}

impl Tab {
    pub const ALL: [Self; 3] = [Self::Clips, Self::Shots, Self::Settings];

    pub fn label(self) -> &'static str {
        match self {
            Self::Clips => "Clips",
            Self::Shots => "Shots",
            Self::Settings => "Settings",
        }
    }
}

/// What there is below the bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    /// There is no recorder, and nobody is trying to change that.
    Stopped,
    FirstRun,
    Tab(Tab),
}

pub struct Shell {
    recorder: Recorder,
    world: World,
    tab: Tab,
    /// The one that was told that it can be seen.
    screen: Screen,
    prefs: Entity<Prefs>,
    updating: Entity<Updating>,
    discord: Entity<Discord>,
    clips: Entity<Clips>,
    shots: Entity<Screenshots>,
    settings: Entity<Settings>,
    /// The first run, while it is on.
    set_up: Option<Entity<SetUp>>,
    toasts: Toasts,
    /// Where the keyboard is while it is on no control.
    focus: FocusHandle,
    /// Waits for the moment at which time alone changes what is shown. Dropping
    /// it calls that off.
    look: Option<Task<()>>,
    /// The same for the next toast to go.
    tidy: Option<Task<()>>,
}

impl Shell {
    /// `told` is what the recorder says unasked.
    pub fn new(
        world: World,
        mut told: mpsc::UnboundedReceiver<Notice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let me = Me {
            version: env!("CARGO_PKG_VERSION").to_string(),
            exe: std::env::current_exe().and_then(std::fs::canonicalize).ok(),
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        cx.spawn_in(window, async move |this, cx| {
            while let Some(notice) = told.next().await {
                let heard = this.update_in(cx, |shell, window, cx| shell.hear(notice, window, cx));
                if heard.is_err() {
                    return;
                }
            }
        })
        .detach();
        // The control the keyboard was on is gone, say with its clip. This is said while
        // the window is being drawn. Taken at once, the keyboard would be back, but no new
        // picture would show it, and a screen reader would hear that it is nowhere.
        cx.on_focus_lost(window, |_, window, cx| {
            cx.defer_in(window, |shell, window, cx| shell.take_keyboard(window, cx));
        })
        .detach();

        let prefs = cx.new(|_| Prefs::new(&world));
        let updating = cx.new(|_| Updating::new(Arc::clone(&world.updater)));
        let discord = cx.new(|_| Discord::new(&world));
        let clips = cx.new(|cx| Clips::new(world.clone(), discord.clone(), window, cx));
        let shots = cx.new(|cx| Screenshots::new(world.clone(), prefs.clone(), cx));
        let settings = cx.new(|cx| {
            let (world, prefs) = (world.clone(), prefs.clone());
            Settings::new(world, prefs, updating.clone(), discord.clone(), window, cx)
        });
        say_what_it_says(&prefs, cx);
        say_what_it_says(&discord, cx);
        say_what_it_says(&clips, cx);
        say_what_it_says(&shots, cx);
        // Whether to look for a newer Trix is a setting.
        cx.observe(&prefs, |shell, prefs, cx| {
            let prefs = prefs.read(cx);
            if prefs.usable() {
                let config = prefs.shown();
                shell.updating.update(cx, |updating, cx| updating.settings_known(&config, cx));
            }
        })
        .detach();
        cx.subscribe_in(&updating, window, |shell, _, event, window, cx| match event {
            UpdatingEvent::Say(toast) => shell.say(toast.clone(), cx),
            UpdatingEvent::Close => window.remove_window(),
        })
        .detach();
        cx.observe_in(&updating, window, |shell, updating, window, cx| {
            let is = updating.read(cx).is_replacing();
            shell.on(Input::Replacing(is), window, cx);
        })
        .detach();

        cx.subscribe_in(&clips, window, |shell, _, _: &SetUpSharing, window, cx| {
            shell.show(Tab::Settings, window, cx);
            shell.settings.update(cx, |page, cx| page.show_sharing(window, cx));
        })
        .detach();

        let recorder_running = world.link.is_there();
        let mut shell = Self {
            recorder: Recorder::new(me, cx.background_executor().now()),
            world,
            tab: Tab::Clips,
            screen: Screen::Tab(Tab::Clips),
            prefs,
            updating,
            discord,
            clips,
            shots,
            settings,
            set_up: None,
            toasts: Toasts::default(),
            focus,
            look: None,
            tidy: None,
        };
        shell.on(Input::Opened { recorder_running }, window, cx);
        shell
    }

    pub fn recorder(&self) -> &Recorder {
        &self.recorder
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// There is nothing to go to yet, and nothing to pause.
    pub fn is_setting_up(&self) -> bool {
        self.set_up.is_some()
    }

    #[cfg(test)]
    pub fn clips(&self) -> &Entity<Clips> {
        &self.clips
    }

    #[cfg(test)]
    pub fn shots(&self) -> &Entity<Screenshots> {
        &self.shots
    }

    #[cfg(test)]
    pub fn settings(&self) -> &Entity<Settings> {
        &self.settings
    }

    #[cfg(test)]
    pub fn updating(&self) -> &Entity<Updating> {
        &self.updating
    }

    /// What the messages in the corner say.
    #[cfg(test)]
    pub fn said(&self) -> Vec<String> {
        self.toasts.iter().map(|(_, toast)| toast.text.to_string()).collect()
    }

    pub fn show(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let again = std::mem::replace(&mut self.tab, tab) == tab;
        // From one clip, screenshot or game back to all of them.
        match tab {
            Tab::Clips if again => self.clips.update(cx, |clips, cx| clips.back(window, cx)),
            Tab::Shots if again => self.shots.update(cx, |shots, cx| shots.back(window, cx)),
            Tab::Settings if again => self.settings.update(cx, |page, cx| page.back(window, cx)),
            _ => {}
        }
        self.settle(window, cx);
        cx.notify();
    }

    /// Tells the screens which of them can be seen. The others do nothing: a video
    /// would lie over whatever is shown, and be heard.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = match &self.set_up {
            _ if self.recorder.stopped().is_some() => Screen::Stopped,
            Some(_) => Screen::FirstRun,
            None => Screen::Tab(self.tab),
        };
        let before = std::mem::replace(&mut self.screen, now);
        if before == now {
            return;
        }
        match before {
            Screen::Tab(Tab::Clips) => self.clips.update(cx, |clips, cx| clips.left(window, cx)),
            Screen::Tab(Tab::Shots) => self.shots.update(cx, |shots, cx| shots.left(window, cx)),
            Screen::Tab(Tab::Settings) => {
                self.settings.update(cx, |page, cx| page.left(window, cx))
            }
            Screen::Stopped | Screen::FirstRun => {}
        }
        match now {
            Screen::Tab(Tab::Shots) => self.shots.update(cx, |shots, cx| shots.opened(window, cx)),
            Screen::Tab(Tab::Settings) => self.settings.update(cx, |page, cx| page.opened(cx)),
            Screen::Tab(Tab::Clips) | Screen::Stopped | Screen::FirstRun => {}
        }
    }

    /// What the recorder says unasked.
    fn hear(&mut self, notice: Notice, window: &mut Window, cx: &mut Context<Self>) {
        let input = match notice {
            Notice::Connected { status, peer } => {
                self.prefs.update(cx, |prefs, cx| prefs.connected(&status, cx));
                self.discord.update(cx, |discord, cx| discord.connected(cx));
                self.clips.update(cx, |clips, cx| clips.connected(&status, window, cx));
                self.shots.update(cx, |shots, cx| shots.connected(&status, window, cx));
                if self.screen == Screen::Tab(Tab::Settings) {
                    self.settings.update(cx, |page, cx| page.opened(cx));
                }
                if let Some(set_up) = &self.set_up {
                    set_up.update(cx, |set_up, cx| set_up.connected(cx));
                }
                Input::Connected { status, peer }
            }
            Notice::Disconnected => {
                self.prefs.update(cx, |prefs, cx| prefs.disconnected(cx));
                self.discord.update(cx, |discord, cx| discord.disconnected(cx));
                self.clips.update(cx, |clips, cx| clips.disconnected(window, cx));
                self.shots.update(cx, |shots, cx| shots.disconnected(window, cx));
                Input::Disconnected
            }
            Notice::Event(event) => {
                self.prefs.update(cx, |prefs, cx| prefs.event(&event, cx));
                self.discord.update(cx, |discord, cx| discord.event(&event, cx));
                self.clips.update(cx, |clips, cx| clips.event(&event, window, cx));
                self.shots.update(cx, |shots, cx| shots.event(&event, window, cx));
                self.settings.update(cx, |page, cx| page.event(&event, cx));
                if let Some(set_up) = &self.set_up {
                    set_up.update(cx, |set_up, cx| set_up.event(&event, cx));
                }
                if let Some(toast) = complaint(&event) {
                    self.say(toast, cx);
                }
                Input::Event(event)
            }
        };
        self.on(input, window, cx);
        if self.recorder.is_setting_up() && self.set_up.is_none() {
            self.begin_set_up(window, cx);
        }
    }

    fn begin_set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let set_up = cx.new(|cx| SetUp::new(&self.world, self.prefs.clone(), window, cx));
        cx.subscribe_in(&set_up, window, |shell, _, event, window, cx| match event {
            SetUpEvent::Say(toast) => shell.say(toast.clone(), cx),
            SetUpEvent::Done => {
                shell.set_up = None;
                shell.prefs.update(cx, |prefs, _| prefs.set_first_run(false));
                shell.on(Input::SetUp, window, cx);
                shell.take_keyboard(window, cx);
            }
        })
        .detach();
        self.set_up = Some(set_up);
        self.settle(window, cx);
        cx.notify();
    }

    fn say(&mut self, toast: Toast, cx: &mut Context<Self>) {
        // It may come to stand where the video is, and would not be seen.
        self.clips.update(cx, |clips, cx| clips.stop_preview(cx));
        self.toasts.add(toast, cx.background_executor().now());
        self.tidy_up(cx);
    }

    fn tidy_up(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.toasts.tidy(now);
        self.tidy = self.toasts.next_look().map(|at| {
            let moment = cx.background_executor().timer(at.saturating_duration_since(now));
            cx.spawn(async move |this, cx| {
                moment.await;
                let _ = this.update(cx, |shell, cx| shell.tidy_up(cx));
            })
        });
        cx.notify();
    }

    fn take_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match self.screen {
            Screen::Tab(Tab::Clips) => self.clips.read(cx).focus().cloned(),
            Screen::Tab(Tab::Shots) => self.shots.read(cx).focus().cloned(),
            Screen::FirstRun => self.set_up.as_ref().map(|it| it.read(cx).focus().clone()),
            Screen::Tab(Tab::Settings) | Screen::Stopped => None,
        };
        window.focus(focus.as_ref().unwrap_or(&self.focus), cx);
    }

    /// A key the focused control did not want.
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.screen {
            Screen::Tab(Tab::Clips) => {
                self.clips.update(cx, |clips, cx| clips.key(event, window, cx));
            }
            Screen::Tab(Tab::Shots) => {
                self.shots.update(cx, |shots, cx| shots.key(event, window, cx));
            }
            Screen::Tab(Tab::Settings) => {
                self.settings.update(cx, |page, cx| page.key(event, window, cx));
            }
            Screen::Stopped | Screen::FirstRun => {}
        }
    }

    /// Tab went somewhere.
    fn tabbed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.screen {
            Screen::Tab(Tab::Clips) => {
                self.clips.update(cx, |clips, cx| clips.tabbed(window, cx));
            }
            Screen::Tab(Tab::Shots) => {
                self.shots.update(cx, |shots, cx| shots.tabbed(window, cx));
            }
            Screen::Tab(Tab::Settings) => {
                self.settings.update(cx, |page, cx| page.tabbed(window, cx));
            }
            Screen::Stopped | Screen::FirstRun => {}
        }
    }

    pub fn on(&mut self, input: Input, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some(order) = self.recorder.handle(input, now) {
            self.carry_out(order, window, cx);
        }
        self.look = self.recorder.next_look(now).map(|at| {
            let moment = cx.background_executor().timer(at.saturating_duration_since(now));
            cx.spawn_in(window, async move |this, cx| {
                moment.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.on(Input::TimePassed, window, cx);
                });
            })
        });
        let recording = self.recorder.is_recording();
        self.settings.update(cx, |page, cx| page.set_recording(recording, cx));
        self.settle(window, cx);
        cx.notify();
    }

    fn carry_out(&mut self, order: Order, window: &mut Window, cx: &mut Context<Self>) {
        let link = Arc::clone(&self.world.link);
        let work: Task<Outcome> = match order {
            Order::Ensure => cx.background_spawn(async move { Outcome::Running(link.ensure()) }),
            Order::Replace => cx.background_spawn(async move { replace(&*link) }),
            Order::Arm => cx.background_spawn(async move {
                link.ask("arm", Map::new()).map_or(Outcome::Unanswered, Outcome::Armed)
            }),
            Order::Disarm => cx.background_spawn(async move {
                link.ask("disarm", Map::new())
                    .map_or(Outcome::Unanswered, |answer| Outcome::Disarmed(answer.map(drop)))
            }),
            Order::ChooseFolder => self.choose_folder(window, cx),
            Order::ChooseMonitor => {
                self.show(Tab::Settings, window, cx);
                return self.settings.update(cx, |page, cx| page.show_monitor(window, cx));
            }
            Order::CopyDiagnostics => {
                let copying = diagnostics::copy(link, cx);
                cx.background_spawn(async move {
                    copying.await;
                    Outcome::DiagnosticsCopied(Ok(()))
                })
            }
            Order::Close => return window.remove_window(),
        };
        cx.spawn_in(window, async move |this, cx| {
            let outcome = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.on(Input::Done(outcome), window, cx);
            });
        })
        .detach();
    }

    fn choose_folder(&self, window: &Window, cx: &mut Context<Self>) -> Task<Outcome> {
        let link = Arc::clone(&self.world.link);
        let now = words(&self.prefs.read(cx).shown(), "clip_dir_resolved").into();
        let picked = (self.world.dialogs)(Pick::ClipsFolder(now), handle_of(window));
        cx.background_spawn(async move {
            match picked.await {
                Ok(Ok(Some(folder))) => use_folder(&*link, folder),
                Ok(Err(why)) => Outcome::FolderChosen(Err(why)),
                Ok(Ok(None)) | Err(_) => Outcome::FolderChosen(Ok(())),
            }
        })
    }
}

/// Whatever it wants to say goes to the corner of the window.
fn say_what_it_says<T: EventEmitter<Toast>>(who: &Entity<T>, cx: &mut Context<Shell>) {
    cx.subscribe(who, |shell, _, toast: &Toast, cx| shell.say(toast.clone(), cx)).detach();
}

/// Has the recorder at the other end exit, and ours take its place.
fn replace(link: &dyn Link) -> Outcome {
    match link.stop() {
        // It may have gone by itself before it could be asked.
        Err(why) if link.is_there() => Outcome::StillThere(why),
        _ => Outcome::Running(link.ensure()),
    }
}

fn use_folder(link: &dyn Link, folder: String) -> Outcome {
    let args = Map::from_iter([("clip_dir".to_string(), Value::from(folder))]);
    link.ask("config.set", args)
        .map_or(Outcome::Unanswered, |answer| Outcome::FolderChosen(answer.map(drop)))
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = cx.background_executor().now();
        let screen = match (self.recorder.stopped(), &self.set_up, self.tab) {
            (Some(why), ..) => stopped(why, cx).into_any_element(),
            (None, Some(set_up), _) => set_up.clone().into_any_element(),
            (None, None, Tab::Clips) => self.clips.clone().into_any_element(),
            (None, None, Tab::Shots) => self.shots.clone().into_any_element(),
            (None, None, Tab::Settings) => self.settings.clone().into_any_element(),
        };
        let clips = (self.screen == Screen::Tab(Tab::Clips)).then(|| self.clips.read(cx));
        let corner = clips.map_or(Corner::above(0.0), |clips| clips.corner());
        // Nothing but the video, then.
        let full = clips.is_some_and(|clips| clips.is_full(cx));
        let bar = self.recorder.bar(now).filter(|_| !full);
        let update = update_line(&self.updating, cx).filter(|_| !full && self.set_up.is_none());
        div()
            .id("trix")
            .track_focus(&self.focus)
            .on_action(cx.listener(|shell, _: &NextControl, window, cx| {
                window.focus_next(cx);
                shell.tabbed(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &PreviousControl, window, cx| {
                window.focus_prev(cx);
                shell.tabbed(window, cx);
            }))
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .bg(BACKGROUND)
            .text_color(TEXT)
            .font_family(font())
            .text_size(px(T_BODY))
            .line_height(relative(LINE_HEIGHT))
            .children((!full).then(|| title_bar(self, window, cx)))
            .children(bar.map(|bar| problem_bar(bar, cx)))
            .children(update)
            .child(screen)
            .children((!full).then(|| toasts(&self.toasts, corner)))
    }
}
