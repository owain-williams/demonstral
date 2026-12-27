//! The library: the first screen, listing recordings.

use demonstral_platform_macos::{CaptureSupport, capture_support};
use gpui::{
    Context, Div, FocusHandle, FontWeight, Role, Subscription, Window, div, img, prelude::*, px,
    text,
};

use crate::{
    CloseWindow,
    assets::{LOCKUP_DARK, LOCKUP_LIGHT},
    theme::{Palette, is_dark, tokens},
};

/// The route from a demonstration to a handoff, in order.
const STAGES: [(&str, &str, &str); 3] = [
    (
        "01",
        "Capture",
        "Choose the windows to record, then do the task as you normally would.",
    ),
    (
        "02",
        "Review",
        "Check each step, explain its intent and remove anything sensitive.",
    ),
    (
        "03",
        "Hand off",
        "Export an agent-ready workflow bundle once every step is reviewed.",
    ),
];

pub struct Library {
    focus: FocusHandle,
    _appearance: Subscription,
}

impl Library {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Focused so that window actions such as Close work from the keyboard.
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            focus,
            _appearance: cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
        }
    }
}

impl Render for Library {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens();
        let palette = tokens.palette(window.appearance());
        let lockup = if is_dark(window.appearance()) {
            LOCKUP_DARK
        } else {
            LOCKUP_LIGHT
        };

        div()
            .id("library")
            .track_focus(&self.focus)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.background)
            .text_color(palette.foreground)
            .font_family(tokens.font.body.family.clone())
            .text_size(tokens.type_size.body())
            .child(
                div()
                    .flex_none()
                    .px(px(32.))
                    .py(px(24.))
                    .border_b_1()
                    .border_color(palette.border)
                    .child(
                        // The supplied lockup artwork is 568 by 128.
                        img(lockup)
                            .id("lockup")
                            .role(Role::Image)
                            .aria_label("Demonstral")
                            .w(px(142.))
                            .h(px(32.)),
                    ),
            )
            .child(
                div()
                    .id("library-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(32.))
                    .py(px(48.))
                    .child(empty_state(palette)),
            )
    }
}

fn empty_state(palette: &Palette) -> Div {
    let tokens = tokens();
    div()
        .max_w(px(880.))
        .flex()
        .flex_col()
        .gap(px(48.))
        .child(
            div()
                .max_w(px(600.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .id("empty-heading")
                        .role(Role::Heading)
                        .aria_level(1)
                        .aria_label("No recordings yet")
                        .font_family(tokens.font.display.family.clone())
                        .font_weight(FontWeight::BOLD)
                        .text_size(tokens.type_size.heading())
                        .child("No recordings yet"),
                )
                .child(
                    div()
                        .text_size(tokens.type_size.body_large())
                        .line_height(px(24.))
                        .child(text!(
                            "Your recordings will be listed here. Each one turns a task \
                             you demonstrate into steps you can review and hand to an AI agent."
                        )),
                )
                .children(capture_notice().map(|notice| {
                    div()
                        .text_color(palette.muted)
                        .line_height(px(20.))
                        .child(text!(notice))
                })),
        )
        .child(
            div()
                .flex()
                .gap(px(24.))
                .children(STAGES.map(|stage| stage_column(stage, palette))),
        )
}

fn stage_column(
    (number, title, description): (&'static str, &str, &str),
    palette: &Palette,
) -> Div {
    let tokens = tokens();
    div()
        .flex_1()
        .min_w_0()
        .pt(px(16.))
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .font_family(tokens.font.mono.family.clone())
                .text_size(tokens.type_size.caption())
                .text_color(palette.muted)
                .child(text!(id = (number, 0usize), number)),
        )
        .child(
            div()
                .font_family(tokens.font.display.family.clone())
                .font_weight(FontWeight::BOLD)
                .text_size(tokens.type_size.subhead())
                .child(text!(id = (number, 1usize), title.to_owned())),
        )
        .child(
            div()
                .line_height(px(20.))
                .text_color(palette.muted)
                .child(text!(id = (number, 2usize), description.to_owned())),
        )
}

/// Says why there is no way to start a recording, when there is none.
fn capture_notice() -> Option<&'static str> {
    match capture_support() {
        CaptureSupport::NotImplemented => {
            Some("This build cannot record yet. It does not observe input or capture any window.")
        }
    }
}
