//! The form that creates a draft demonstration.

use demonstral_storage::{Error, SessionId, SessionStore};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding,
    ScrollHandle, SharedString, Window, actions, div, prelude::*, px, text,
};

use crate::{scrolling::follow, text_input::TextInput, theme, ui};

actions!(new_demonstration, [Submit]);

const KEY_CONTEXT: &str = "NewDemonstration";

pub fn key_bindings() -> impl IntoIterator<Item = KeyBinding> {
    // Only while typing: on a button, Return presses that button.
    [KeyBinding::new(
        "enter",
        Submit,
        Some("NewDemonstration > TextInput"),
    )]
}

pub enum NewDemonstrationEvent {
    Created(SessionId),
    Cancelled,
}

pub struct NewDemonstration {
    store: SessionStore,
    name: Entity<TextInput>,
    goal: Entity<TextInput>,
    problem: Option<SharedString>,
    is_saving: bool,
    /// What the screen around this scrolls with.
    scroll: ScrollHandle,
}

impl EventEmitter<NewDemonstrationEvent> for NewDemonstration {}

impl NewDemonstration {
    pub fn new(store: SessionStore, scroll: ScrollHandle, cx: &mut Context<Self>) -> Self {
        Self {
            store,
            name: cx.new(|cx| TextInput::new("Name", cx)),
            goal: cx.new(|cx| TextInput::new("Goal (optional)", cx)),
            problem: None,
            is_saving: false,
            scroll,
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        self.is_saving = true;
        let store = self.store.clone();
        let name = self.name.read(cx).text().clone();
        let goal = self.goal.read(cx).text().clone();
        let create = cx.background_spawn(async move { store.create(&name, &goal) });
        cx.spawn_in(window, async move |this, cx| {
            let created = create.await;
            this.update_in(cx, |this, window, cx| {
                this.is_saving = false;
                match created {
                    Ok(id) => cx.emit(NewDemonstrationEvent::Created(id)),
                    Err(error) => {
                        if matches!(error, Error::NameRequired) {
                            window.focus(&this.name.focus_handle(cx), cx);
                        }
                        this.problem = Some(error.to_string().into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Focusable for NewDemonstration {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for NewDemonstration {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme::colors(cx);
        let field = |id: &'static str,
                     label: &'static str,
                     hint: &'static str,
                     input: &Entity<TextInput>| {
            let field = div()
                .id(id)
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(text!(id = "label", label)),
                )
                .child(input.clone())
                .child(
                    div()
                        .text_color(colors.muted)
                        .child(text!(id = "hint", hint)),
                );
            follow((id, 1_usize), Some(&self.scroll), field)
        };

        div()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &Submit, window, cx| this.submit(window, cx)))
            .flex()
            .flex_col()
            .gap(px(24.))
            .max_w(px(640.))
            .child(ui::heading("title", 1, "New demonstration"))
            .child(field(
                "name",
                "Name",
                "What you call this task, such as “Book a dog park”.",
                &self.name,
            ))
            .child(field(
                "goal",
                "Goal (optional)",
                "What should be true when the task is done.",
                &self.goal,
            ))
            .children(
                self.problem
                    .clone()
                    .map(|problem| ui::notice("problem", "Not created", problem, cx)),
            )
            .child(follow(
                "buttons",
                Some(&self.scroll),
                div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        ui::primary_button(
                            "create",
                            "Create draft",
                            cx,
                            cx.listener(|this, _, window, cx| this.submit(window, cx)),
                        )
                        .debug_selector(|| "create".into()),
                    )
                    .child(ui::secondary_button(
                        "cancel",
                        "Cancel",
                        cx,
                        cx.listener(|_, _, _, cx| cx.emit(NewDemonstrationEvent::Cancelled)),
                    )),
            ))
    }
}
