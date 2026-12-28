//! The app window: shows one screen at a time and moves between them.

use demonstral_storage::SessionId;
use gpui::{
    AnyView, App, Context, Entity, FocusHandle, Focusable, KeyBinding, Role, Subscription, Window,
    actions, div, img, prelude::*, px,
};

use crate::{
    assets,
    library::{Library, LibraryEvent},
    new_demonstration::{NewDemonstration, NewDemonstrationEvent},
    session_view::{SessionView, SessionViewEvent},
    system::Services,
    theme::{self, CurrentAppearance, TOKENS},
};

actions!(
    demonstral,
    [
        /// Opens the form for a new demonstration.
        New,
        /// Returns to the library.
        Back,
        FocusNext,
        FocusPrevious,
    ]
);

pub fn key_bindings() -> impl IntoIterator<Item = KeyBinding> {
    [
        KeyBinding::new("cmd-n", New, None),
        KeyBinding::new("escape", Back, None),
        KeyBinding::new("cmd-[", Back, None),
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
    ]
}

enum Screen {
    Library(Entity<Library>),
    New(Entity<NewDemonstration>),
    Session(Entity<SessionView>),
}

pub struct Workspace {
    services: Services,
    screen: Screen,
    focus_handle: FocusHandle,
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
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let (screen, events) = Self::library(&services, window, cx);
        Self {
            services,
            screen,
            focus_handle,
            _screen_events: events,
        }
    }

    fn library(
        services: &Services,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Subscription) {
        let library = cx.new(|cx| Library::new(services.store.clone(), cx));
        let events = cx.subscribe_in(&library, window, |this, _, event, window, cx| match event {
            LibraryEvent::New => this.show_new(window, cx),
            LibraryEvent::Open(id) => this.show_session(*id, window, cx),
        });
        (Screen::Library(library), events)
    }

    fn show(
        &mut self,
        (screen, events): (Screen, Subscription),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.screen = screen;
        self._screen_events = events;
        // The control that had focus is gone; start again from the top.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn show_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let library = Self::library(&self.services, window, cx);
        self.show(library, window, cx);
    }

    fn show_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.screen, Screen::New(_)) {
            return;
        }
        let form = cx.new(|cx| NewDemonstration::new(self.services.store.clone(), cx));
        let events = cx.subscribe_in(&form, window, |this, _, event, window, cx| match event {
            NewDemonstrationEvent::Created(id) => this.show_session(*id, window, cx),
            NewDemonstrationEvent::Cancelled => this.show_library(window, cx),
        });
        let first_field = form.focus_handle(cx);
        self.show((Screen::New(form), events), window, cx);
        window.focus(&first_field, cx);
    }

    fn show_session(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let session = cx.new(|cx| SessionView::new(self.services.clone(), id, cx));
        let events = cx.subscribe_in(&session, window, |this, _, event, window, cx| match event {
            SessionViewEvent::Closed => this.show_library(window, cx),
        });
        self.show((Screen::Session(session), events), window, cx);
    }

    fn go_back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Library(_)) {
            self.show_library(window, cx);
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

        div()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &New, window, cx| this.show_new(window, cx)))
            .on_action(cx.listener(Self::go_back))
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
            .child(
                div()
                    .id("content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(32.))
                    .py(px(32.))
                    .child(screen),
            )
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests;
