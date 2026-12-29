//! The app window: shows one screen at a time and moves between them.

use std::sync::Arc;

use demonstral_platform::AppWindow;
use demonstral_storage::{LiveRecording, SessionId};
use gpui::{
    AnyView, App, Context, Entity, FocusHandle, Focusable, KeyBinding, Point, Role, ScrollHandle,
    SharedString, Subscription, Window, WindowHandle, actions, div, img, prelude::*, px,
};

use crate::{
    assets,
    library::{Library, LibraryEvent},
    new_demonstration::{NewDemonstration, NewDemonstrationEvent},
    recorder::{Panel, Recorder, RecorderEvent, RecordingScreen},
    review::Review,
    scrolling,
    session_view::{Next, SessionView, SessionViewEvent},
    system::Services,
    theme::{self, CurrentAppearance, TOKENS},
    ui,
};

actions!(
    demonstral,
    [
        /// Opens the form for a new demonstration.
        New,
        /// Returns to the library.
        Back,
        /// Reverses the last change to the demonstration that is being reviewed.
        Undo,
        /// Makes the change again that was undone last.
        Redo,
        FocusNext,
        FocusPrevious,
    ]
);

pub fn key_bindings() -> impl IntoIterator<Item = KeyBinding> {
    [
        KeyBinding::new("cmd-n", New, None),
        KeyBinding::new("escape", Back, None),
        KeyBinding::new("cmd-[", Back, None),
        KeyBinding::new("cmd-z", Undo, None),
        KeyBinding::new("cmd-shift-z", Redo, None),
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
    ]
}

enum Screen {
    Library(Entity<Library>),
    New(Entity<NewDemonstration>),
    Session(Entity<SessionView>),
    /// Stays until the recording has ended.
    Recording(Entity<RecordingScreen>),
}

pub struct Workspace {
    services: Services,
    screen: Screen,
    focus_handle: FocusHandle,
    /// Of every screen that does not fill the window.
    scroll: ScrollHandle,
    panel: Option<WindowHandle<Panel>>,
    /// Something the user has to know about the recording that just ended.
    problem: Option<SharedString>,
    _screen_events: Subscription,
}

impl Workspace {
    pub fn new(services: Services, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(CurrentAppearance(window.appearance()));
        // GPUI reports appearance changes but does not redraw for them.
        cx.observe_window_appearance(window, |_, window, cx| {
            cx.set_global(CurrentAppearance(window.appearance()));
            window.refresh();
        })
        .detach();
        // GPUI does not ask macOS. The setting can be changed while another app is in use.
        cx.set_reduce_motion(services.system.reduces_motion());
        cx.observe_window_activation(window, |this, _, cx| {
            cx.set_reduce_motion(this.services.system.reduces_motion());
        })
        .detach();
        // Otherwise the focus would be nowhere, and could not be seen.
        cx.on_focus_lost(window, |this, window, cx| {
            scrolling::restore_focus(&this.focus_handle, window, cx);
        })
        .detach();
        // The recorder panel must not keep the app running without this window. Quitting
        // stops and saves a recording.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            // The window and its screen are gone before GPUI tells anyone that the app quits.
            this.read_with(cx, |this, cx| this.save_before_exit(cx))
                .ok();
            cx.quit();
            true
        });
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let scroll = ScrollHandle::new();
        let (screen, events) = Self::library(&services, None, scroll.clone(), window, cx);
        Self {
            services,
            screen,
            focus_handle,
            scroll,
            panel: None,
            problem: None,
            _screen_events: events,
        }
    }

    fn save_before_exit(&self, cx: &App) {
        if let Screen::Session(session) = &self.screen
            && let Some(review) = session.read(cx).review()
        {
            review.read(cx).save_before_exit();
        }
    }

    fn library(
        services: &Services,
        returning: Option<SessionId>,
        scroll: ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Subscription) {
        let store = services.store.clone();
        let library = cx.new(|cx| Library::new(store, returning, scroll, window, cx));
        let events = cx.subscribe_in(&library, window, |this, _, event, window, cx| match event {
            LibraryEvent::New => this.show_new(window, cx),
            LibraryEvent::Open(id) => this.show_session(*id, window, cx),
        });
        (Screen::Library(library), events)
    }

    /// `focus` is where the keyboard goes on, because the control that was used is gone.
    fn show(
        &mut self,
        (screen, events): (Screen, Subscription),
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.screen = screen;
        self.problem = None;
        self._screen_events = events;
        self.scroll.set_offset(Point::default());
        window.focus(focus, cx);
        cx.notify();
    }

    /// `returning` is the session that the user comes from.
    fn show_library(
        &mut self,
        returning: Option<SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scroll = self.scroll.clone();
        let library = Self::library(&self.services, returning, scroll, window, cx);
        let focus = match &library.0 {
            Screen::Library(library) => library.read(cx).new_focus().clone(),
            _ => self.focus_handle.clone(),
        };
        self.show(library, &focus, window, cx);
    }

    fn show_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.screen {
            Screen::New(_) | Screen::Recording(_) => return,
            Screen::Session(session) => {
                let session = session.clone();
                session.update(cx, |session, cx| session.close(Next::New, window, cx));
                return;
            }
            Screen::Library(_) => {}
        }
        self.open_new(window, cx);
    }

    fn open_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx
            .new(|cx| NewDemonstration::new(self.services.store.clone(), self.scroll.clone(), cx));
        let events = cx.subscribe_in(&form, window, |this, _, event, window, cx| match event {
            NewDemonstrationEvent::Created(id) => this.show_session(*id, window, cx),
            NewDemonstrationEvent::Cancelled => this.show_library(None, window, cx),
        });
        let first_field = form.focus_handle(cx);
        self.show((Screen::New(form), events), &first_field, window, cx);
    }

    fn show_session(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let session = cx
            .new(|cx| SessionView::new(self.services.clone(), id, self.scroll.clone(), window, cx));
        let events = cx.subscribe_in(
            &session,
            window,
            move |this, _, event, window, cx| match event {
                SessionViewEvent::Closed(Next::Library) => this.show_library(Some(id), window, cx),
                SessionViewEvent::Closed(Next::New) => this.open_new(window, cx),
                SessionViewEvent::Started {
                    name,
                    windows,
                    live,
                } => {
                    let (name, windows) = (name.clone(), windows.clone());
                    this.show_recording(id, name, windows, live.clone(), window, cx);
                }
            },
        );
        let back = session.read(cx).back_focus().clone();
        self.show((Screen::Session(session), events), &back, window, cx);
    }

    fn show_recording(
        &mut self,
        id: SessionId,
        name: String,
        windows: Vec<AppWindow>,
        live: Arc<LiveRecording>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let services = self.services.clone();
        let recorder = cx.new(|cx| Recorder::new(id, name, windows, live, services, cx));
        let events = cx.subscribe_in(&recorder, window, |this, recorder, event, window, cx| {
            let RecorderEvent::Ended = event else {
                return;
            };
            let id = recorder.read(cx).id;
            let unsaved = recorder.read(cx).problem();
            let has_problem = unsaved.is_some();
            // The session itself may not say why, if the disk refused that as well.
            let problem = unsaved.or_else(|| this.problem.take());
            this.show_session(id, window, cx);
            this.problem = problem;
            // After a problem the panel stays to say so, because the user is probably
            // looking at another app.
            if let Some(panel) = this.panel.take()
                && !has_problem
            {
                // Fails only if it was closed already.
                let _ = panel.update(cx, |_, window, _| window.remove_window());
            }
        });
        let opening = Panel::open(recorder.clone(), window, cx);
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            this.update(cx, |this, cx| match opened {
                Ok(panel) if matches!(this.screen, Screen::Recording(_)) => {
                    this.panel = Some(panel);
                }
                // The recording ended while the panel was opening.
                Ok(panel) => {
                    let _ = panel.update(cx, |_, window, _| window.remove_window());
                }
                // Recording must never go on without its panel.
                Err(_) => {
                    this.problem = Some(
                        "The recorder panel could not be opened, so the recording was stopped."
                            .into(),
                    );
                    if let Screen::Recording(screen) = &this.screen {
                        let recorder = screen.read(cx).recorder().clone();
                        recorder.update(cx, |recorder, cx| recorder.stop(cx));
                    }
                }
            })
            .ok();
        })
        .detach();
        let screen = cx.new(|cx| RecordingScreen::new(recorder, self.scroll.clone(), cx));
        let pause = screen.read(cx).toggle_focus().clone();
        self.show((Screen::Recording(screen), events), &pause, window, cx);
    }

    /// Works wherever the focus is.
    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = self.review(cx) {
            review.update(cx, |review, cx| review.undo(window, cx));
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = self.review(cx) {
            review.update(cx, |review, cx| review.redo(window, cx));
        }
    }

    fn review(&self, cx: &App) -> Option<Entity<Review>> {
        match &self.screen {
            Screen::Session(session) => session.read(cx).review().cloned(),
            _ => None,
        }
    }

    fn go_back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        match &self.screen {
            Screen::Library(_) | Screen::Recording(_) => {}
            Screen::New(_) => self.show_library(None, window, cx),
            Screen::Session(session) => {
                let session = session.clone();
                session.update(cx, |session, cx| session.close(Next::Library, window, cx));
            }
        }
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme::colors(cx);
        let appearance = cx.global::<CurrentAppearance>().0;
        let screen: AnyView = match &self.screen {
            Screen::Library(view) => view.clone().into(),
            Screen::New(view) => view.clone().into(),
            Screen::Session(view) => view.clone().into(),
            Screen::Recording(view) => view.clone().into(),
        };

        let header = div()
            .flex_none()
            .px(px(32.))
            .py(px(16.))
            .border_b_1()
            .border_color(colors.border)
            .child(
                // The lockup artboard is 568 x 128; its minimum width is 140 px.
                img(assets::lockup(appearance))
                    .id("logo")
                    .role(Role::Image)
                    .aria_label("Demonstral")
                    .w(px(177.5))
                    .h(px(40.)),
            );

        let problem = self.problem.clone().map(|problem| {
            let notice = ui::notice("problem", "Recording stopped", problem, cx);
            div().flex_none().pb(px(24.)).child(notice)
        });
        // Its panes scroll one by one, so that text and images stay in view together.
        let fills = matches!(&self.screen, Screen::Session(view) if view.read(cx).is_review());
        let content = div().id("content").flex_1().min_h_0();
        let content = if fills {
            content
                .flex()
                .flex_col()
                .px(px(24.))
                .py(px(16.))
                .children(problem)
                .child(div().flex_1().min_h_0().child(screen))
        } else {
            content
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .p(px(32.))
                .children(problem)
                .child(screen)
        };

        let root = div().track_focus(&self.focus_handle);
        let root = if fills {
            root
        } else {
            scrolling::with_keys(root, &self.scroll)
        };
        root.on_action(cx.listener(|this, _: &New, window, cx| this.show_new(window, cx)))
            .on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.foreground)
            .font_family(TOKENS.font.body.family.clone())
            .text_size(px(TOKENS.type_size.body))
            .child(header)
            .child(content)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests;

#[cfg(all(test, target_os = "macos"))]
mod recording_tests;

#[cfg(all(test, target_os = "macos"))]
mod review_tests;

#[cfg(all(test, target_os = "macos"))]
mod keyboard_tests;

#[cfg(all(test, target_os = "macos"))]
mod journey_tests;

#[cfg(all(test, target_os = "macos"))]
mod baseline_tests;
