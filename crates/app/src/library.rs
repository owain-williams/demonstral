//! The library: the first screen, listing saved demonstrations.

use demonstral_platform::{CaptureSupport, capture_support};
use gpui::{Context, FontWeight, Role, Window, WindowAppearance, div, img, prelude::*, px, text};

use crate::{
    assets,
    theme::{self, TOKENS},
};

const WORKFLOW: [(&str, &str); 3] = [
    (
        "Capture",
        "Choose the windows to show, then start. Nothing is recorded until you do.",
    ),
    (
        "Review",
        "Check the evidence for each step, say what it is for, and remove anything sensitive.",
    ),
    (
        "Hand off",
        "Export the reviewed steps as a workflow bundle an AI agent can read.",
    ),
];

pub struct Library {
    appearance: WindowAppearance,
}

impl Library {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // GPUI reports appearance changes but does not redraw for them.
        cx.observe_window_appearance(window, |library, window, cx| {
            library.appearance = window.appearance();
            cx.notify();
        })
        .detach();
        Self {
            appearance: window.appearance(),
        }
    }
}

impl Render for Library {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let appearance = self.appearance;
        let colors = theme::palette(appearance);
        let fonts = &TOKENS.font;
        let sizes = &TOKENS.type_size;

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

        let steps = WORKFLOW
            .iter()
            .enumerate()
            .map(|(index, (name, description))| {
                div()
                    .flex()
                    .gap(px(16.))
                    .py(px(16.))
                    .border_t_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .flex_none()
                            .w(px(24.))
                            .font_family(fonts.mono.family.clone())
                            .text_color(colors.muted)
                            .child(text!(id = ("number", index), (index + 1).to_string())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(80.))
                            .font_weight(FontWeight::BOLD)
                            .child(text!(id = ("name", index), *name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(colors.muted)
                            .child(text!(id = ("description", index), *description)),
                    )
            });

        let availability = match capture_support() {
            CaptureSupport::NotImplemented => {
                "Recording is not available in this build. It is still being developed."
            }
        };

        let empty_state = div()
            .flex()
            .flex_col()
            .max_w(px(640.))
            .child(
                div()
                    .id("empty-heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label("No demonstrations yet")
                    .font_family(fonts.display.family.clone())
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(sizes.subhead))
                    .child("No demonstrations yet"),
            )
            .child(
                div()
                    .mt(px(8.))
                    .mb(px(24.))
                    .text_size(px(sizes.body_large))
                    .text_color(colors.muted)
                    .child(text!(
                        "Show a task once and keep it as steps you can review and hand to an \
                         agent. Your demonstrations will be listed here."
                    )),
            )
            .children(steps)
            .child(
                div()
                    .pt(px(16.))
                    .border_t_1()
                    .border_color(colors.border)
                    .child(text!(availability)),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.foreground)
            .font_family(fonts.body.family.clone())
            .text_size(px(sizes.body))
            .child(header)
            .child(
                div()
                    .id("content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(32.))
                    .py(px(32.))
                    .child(
                        div()
                            .id("title")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label("Library")
                            .mb(px(32.))
                            .font_family(fonts.display.family.clone())
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(sizes.heading))
                            .child("Library"),
                    )
                    .child(empty_state),
            )
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::sync::Arc;

    use gpui::{HeadlessAppContext, Rgba, size};
    use gpui_platform_apple::AppleTextSystem;

    use super::*;
    use crate::assets::{BrandAssets, fonts};

    /// Renders the library off screen in both appearances. Needs a Metal device but
    /// no macOS permission. Set `DEMONSTRAL_RENDER_DIR` to keep the images.
    #[test]
    #[ignore = "needs a Metal GPU, which CI runners may not provide"]
    fn renders_in_light_and_dark() {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(BrandAssets),
            gpui_platform::current_headless_renderer,
        );
        cx.update(|cx| cx.text_system().add_fonts(fonts()).unwrap());

        for (name, appearance) in [
            ("light", WindowAppearance::Light),
            ("dark", WindowAppearance::Dark),
        ] {
            let window = cx
                .open_window(size(px(960.), px(640.)), |_, cx| {
                    cx.new(|_| Library { appearance })
                })
                .unwrap();
            // The logo is decoded in the background, then drawn on the next frame.
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let image = cx.capture_screenshot(window.into()).unwrap();
            if let Some(dir) = std::env::var_os("DEMONSTRAL_RENDER_DIR") {
                let path = std::path::Path::new(&dir).join(format!("library-{name}.png"));
                image.save(path).unwrap();
            }
            let corner = image.get_pixel(image.width() - 1, image.height() - 1).0;
            let expected: Rgba = theme::palette(appearance).background;
            for (actual, expected) in corner.into_iter().zip([expected.r, expected.g, expected.b]) {
                assert!((f32::from(actual) / 255. - expected).abs() < 0.01);
            }
        }
    }
}
