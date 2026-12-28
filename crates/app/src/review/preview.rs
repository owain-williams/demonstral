//! The bundle as it will be exported: its guide as plain text with its images, one part at a
//! time. Nothing in it is interpreted, so nothing can be loaded from elsewhere.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use demonstral_exporter::{Format, Preview, PreviewImage};
use demonstral_model::Requirement;
use gpui::{
    AnyElement, App, Context, Div, ObjectFit, Pixels, Role, SharedString, Stateful, Task, Window,
    div, img, prelude::*, px, text,
};

use super::{
    PageDown, PageUp, Part, Picture, Review, SAVE_DELAY, ScrollDown, ScrollUp, drop_picture,
    evidence, mono, scroll_by,
};
use crate::{
    theme::{self, TOKENS},
    ui,
};

/// Widest that an image of the preview is shown, in points.
const WIDEST_IMAGE: f32 = 640.;

/// Tells work in the background to stop as soon as nobody waits for it any more.
#[derive(Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether that has happened, for the work to ask.
    pub fn check(&self) -> impl Fn() -> bool + Send + use<> {
        let flag = self.0.clone();
        move || flag.load(Ordering::Relaxed)
    }
}

impl Drop for Cancel {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub enum Previewing {
    /// Other things have to be done first, and the user has not asked for a draft.
    Later,
    /// For this revision.
    Preparing(
        u32,
        #[expect(dead_code, reason = "dropping it cancels the work")] (Cancel, Task<()>),
    ),
    Ready(Shown),
    /// For this revision, and why there can be no bundle of it.
    Failed(u32, SharedString),
}

pub struct Shown {
    pub preview: Arc<Preview>,
    /// Index of the part of the guide on screen.
    part: usize,
    /// Those of this part only, by path.
    pictures: HashMap<String, Picture>,
}

impl Previewing {
    pub fn ready(&self) -> Option<&Arc<Preview>> {
        match self {
            Self::Ready(shown) => Some(&shown.preview),
            _ => None,
        }
    }

    fn revision(&self) -> Option<u32> {
        match self {
            Self::Later => None,
            Self::Preparing(revision, _) | Self::Failed(revision, _) => Some(*revision),
            Self::Ready(shown) => Some(shown.preview.revision()),
        }
    }
}

impl Review {
    /// Lets go of the preview, which holds captured text and images.
    pub(super) fn clear_preview(&mut self, cx: &mut App) {
        let old = std::mem::replace(&mut self.export.preview, Previewing::Later);
        if let Previewing::Ready(shown) = old {
            for picture in shown.pictures.into_values() {
                drop_picture(picture, cx);
            }
        }
    }

    /// Lets go of a preview that is not of the current revision, and prepares another one if the
    /// export needs it. A draft is shown again only if the user asks for it.
    pub(super) fn update_preview(&mut self, cx: &mut Context<Self>) {
        if self.export.preview.revision() == Some(self.session.workflow.revision()) {
            return;
        }
        self.clear_preview(cx);
        if self.export.is_open() && self.can_preview() {
            self.prepare_preview(SAVE_DELAY, cx);
        }
    }

    /// Shows what an export would write now, although the review is not complete, or hides it.
    /// Once it is complete, the preview is always there.
    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.can_preview() {
            return;
        }
        if self.export.preview.revision().is_some() {
            self.clear_preview(cx);
            cx.notify();
        } else {
            self.prepare_preview(Duration::ZERO, cx);
        }
    }

    /// Whether everything is done that comes before looking at the final preview.
    pub(super) fn can_preview(&self) -> bool {
        let remaining = self.session.workflow.remaining();
        remaining.iter().all(|r| *r == Requirement::Confirmation)
    }

    pub(super) fn prepare_preview(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.clear_preview(cx);
        cx.notify();
        let is_draft = !self.can_preview();
        let cancel = Cancel::default();
        let is_cancelled = cancel.check();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            // It is made from what is saved, as the export is.
            let Ok((save, saver)) = this.update(cx, |this, cx| (this.save(cx), this.saver.clone()))
            else {
                return;
            };
            let prepared = if save.await {
                let prepare = cx.background_spawn(async move {
                    saver.while_not_writing(|store, id| {
                        if is_draft {
                            Preview::draft(store, id, &is_cancelled)
                        } else {
                            Preview::new(store, id, &is_cancelled)
                        }
                    })
                });
                prepare.await.map_err(|error| error.to_string())
            } else {
                Err("Your latest changes are not saved.".into())
            };
            this.update(cx, |this, cx| {
                this.export.preview = match prepared {
                    Ok(preview) => Previewing::Ready(Shown {
                        preview: Arc::new(preview),
                        part: 0,
                        pictures: HashMap::new(),
                    }),
                    Err(error) => {
                        Previewing::Failed(this.session.workflow.revision(), error.into())
                    }
                };
                this.load_preview_pictures(cx);
                cx.notify();
            })
            .ok();
        });
        let revision = self.session.workflow.revision();
        self.export.preview = Previewing::Preparing(revision, (cancel, task));
    }

    pub(super) fn show_part(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Previewing::Ready(shown) = &mut self.export.preview else {
            return;
        };
        let last = shown.preview.guide(self.export.format).len() - 1;
        shown.part = index.min(last);
        // The button that was pressed is not available at either end.
        if shown.part == 0 {
            window.focus(&self.export.next_focus, cx);
        } else if shown.part == last {
            window.focus(&self.export.previous_focus, cx);
        }
        self.load_preview_pictures(cx);
        cx.notify();
    }

    /// Loads the images of the part on screen, and lets go of any others.
    pub(super) fn load_preview_pictures(&mut self, cx: &mut Context<Self>) {
        let Previewing::Ready(shown) = &mut self.export.preview else {
            return;
        };
        let guide = &shown.preview.guide(self.export.format)[shown.part].markdown;
        let images = guide
            .lines()
            .filter_map(|line| shown.preview.image_in(line));
        let needed: Vec<PreviewImage> = images.cloned().collect();
        let is_needed = |path: &String| needed.iter().any(|image| image.path == *path);
        for (_, picture) in shown.pictures.extract_if(|path, _| !is_needed(path)) {
            drop_picture(picture, cx);
        }
        for image in needed {
            if shown.pictures.contains_key(&image.path) {
                continue;
            }
            let path = image.path.clone();
            let (preview, store) = (shown.preview.clone(), self.store.clone());
            let load = cx.background_spawn(async move {
                let file = preview.read_image(&store, &image);
                evidence::decode(file, (image.width, image.height))
            });
            let loading = cx.spawn({
                let path = path.clone();
                async move |this, cx| {
                    let loaded = load.await;
                    this.update(cx, |this, cx| {
                        if let Previewing::Ready(shown) = &mut this.export.preview {
                            let picture = loaded.map_or_else(Picture::Problem, Picture::Shown);
                            shown.pictures.insert(path, picture);
                            cx.notify();
                        }
                    })
                    .ok();
                }
            });
            shown.pictures.insert(path, Picture::Loading(loading));
        }
    }
}

// What is on screen.
impl Review {
    pub(super) fn preview_parts(&self, window: &Window, cx: &Context<Self>) -> Vec<Part> {
        let about = match self.export.format {
            Format::Folder | Format::Zip => {
                "The guide, workflow.md, exactly as it will be exported, with the final images. It \
                 is shown as plain text, and nothing is loaded from the network."
            }
            Format::Text => {
                "The Markdown file exactly as it will be exported. It names each image that it \
                 leaves out. It is shown as plain text, and nothing is loaded from the network."
            }
        };
        let intro = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(ui::heading("preview", 2, "Preview"))
            .child(
                div()
                    .text_color(theme::colors(cx).muted)
                    .child(text!(id = "about", about)),
            );
        let is_draft = !self.can_preview();
        let is_hidden = matches!(self.export.preview, Previewing::Later);
        let toggle = is_draft.then(|| {
            let label = if is_hidden {
                "Show Markdown preview"
            } else {
                "Hide Markdown preview"
            };
            let toggle = cx.listener(|this: &mut Self, _, _, cx| this.toggle_preview(cx));
            let button = ui::secondary_button("toggle-preview", label, cx, toggle)
                .track_focus(&self.export.toggle_focus)
                .self_start()
                .debug_selector(|| "toggle-preview".into());
            let about = "The review is not complete, so this is a draft.";
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .when(!is_hidden, |part| part.child(text!(id = "draft", about)))
                .child(button)
                .into_any_element()
        });
        let toggle_focus = is_draft.then(|| self.export.toggle_focus.clone());
        let status = |selector: &'static str, message: &'static str| {
            div()
                .debug_selector(move || selector.into())
                .child(text!(id = selector, message))
                .into_any_element()
        };
        let mut parts = Vec::new();
        let shown = match &self.export.preview {
            Previewing::Later => {
                let later = "The final preview appears once there is a goal and every step has a \
                             decision. Until then you can look at a draft.";
                let intro = intro.child(status("preview-later", later));
                parts.push((None, intro.into_any_element()));
                parts.extend(toggle.map(|toggle| (toggle_focus, toggle)));
                return parts;
            }
            Previewing::Preparing(..) => {
                let preparing = "Preparing and checking the bundle…";
                let intro = intro.child(status("preview-preparing", preparing));
                parts.push((None, intro.into_any_element()));
                parts.extend(toggle.map(|toggle| (toggle_focus, toggle)));
                return parts;
            }
            Previewing::Failed(_, error) => {
                let check = cx.listener(|this, _, _, cx| this.prepare_preview(Duration::ZERO, cx));
                let notice = ui::notice(
                    "preview-problem",
                    "! This cannot be exported",
                    error.clone(),
                    cx,
                );
                let again = ui::secondary_button("check-again", "Check again", cx, check)
                    .track_focus(&self.export.next_focus)
                    .self_start()
                    .debug_selector(|| "check-again".into());
                let element = intro
                    .child(notice.debug_selector(|| "preview-problem".into()))
                    .child(again);
                let focus = Some(self.export.next_focus.clone());
                parts.push((focus, element.into_any_element()));
                parts.extend(toggle.map(|toggle| (toggle_focus, toggle)));
                return parts;
            }
            Previewing::Ready(shown) => shown,
        };

        let guide = shown.preview.guide(self.export.format);
        let (part, last) = (shown.part, guide.len() - 1);
        let button = |id: &'static str, label: &'static str, focus, to: Option<usize>| match to {
            Some(to) => {
                let show = cx.listener(move |this: &mut Self, _, window, cx| {
                    this.show_part(to, window, cx);
                });
                ui::secondary_button(id, label, cx, show)
                    .track_focus(focus)
                    .debug_selector(move || id.into())
            }
            None => ui::unavailable_button(id, label, cx),
        };
        let export = &self.export;
        let next = (part < last).then_some(part + 1);
        let navigation = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(button(
                "previous-part",
                "Previous part",
                &export.previous_focus,
                part.checked_sub(1),
            ))
            .child(button("next-part", "Next part", &export.next_focus, next))
            .child(
                div()
                    .debug_selector(move || format!("part-{part}"))
                    .child(text!(
                        id = "part",
                        format!("Part {} of {}: {}", part + 1, guide.len(), guide[part].name)
                    )),
            );
        let focus = if export.previous_focus.is_focused(window) {
            &export.previous_focus
        } else {
            &export.next_focus
        };
        parts.push((None, intro.into_any_element()));
        parts.extend(toggle.map(|toggle| (toggle_focus, toggle)));
        parts.extend([
            (Some(focus.clone()), navigation.into_any_element()),
            // Following its focus would jump to its top on every click in it.
            (None, self.guide_page(shown, cx).into_any_element()),
        ]);
        parts
    }

    /// The part of the guide on screen, with what scrolls the screen while it has the focus.
    fn guide_page(&self, shown: &Shown, cx: &Context<Self>) -> Stateful<Div> {
        const LINE: Pixels = px(48.);
        let link = theme::colors(cx).link;
        let page = |this: &Self| this.export.scroll.bounds().size.height * 0.8;
        page_content(shown, self.export.format, cx)
            .key_context("Preview")
            .track_focus(&self.export.guide_focus)
            .focus(move |style| style.border_color(link))
            .on_action(cx.listener(|this, _: &ScrollUp, _, cx| {
                scroll_by(&this.export.scroll, LINE, cx);
            }))
            .on_action(cx.listener(|this, _: &ScrollDown, _, cx| {
                scroll_by(&this.export.scroll, -LINE, cx);
            }))
            .on_action(cx.listener(move |this, _: &PageUp, _, cx| {
                scroll_by(&this.export.scroll, page(this), cx);
            }))
            .on_action(cx.listener(move |this, _: &PageDown, _, cx| {
                scroll_by(&this.export.scroll, -page(this), cx);
            }))
    }
}

/// The part of the guide on screen, line by line, with each image below the line that shows it.
fn page_content(shown: &Shown, format: Format, cx: &App) -> Stateful<Div> {
    let colors = theme::colors(cx);
    let guide = &shown.preview.guide(format)[shown.part];
    let lines = guide.markdown.lines().enumerate().map(|(index, line)| {
        let image = shown.preview.image_in(line);
        div()
            .min_h(px(TOKENS.type_size.caption * 1.5))
            .child(text!(id = ("line", index), SharedString::from(line)))
            .children(image.map(|image| picture(image, shown.pictures.get(&image.path), cx)))
    });
    div()
        .id("guide")
        .role(Role::Group)
        .aria_label(format!("Preview of {}, read-only", guide.name))
        .debug_selector(|| "guide".into())
        .p(px(16.))
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(px(TOKENS.radius.panel))
        .child(mono(cx).children(lines))
}

fn picture(image: &PreviewImage, picture: Option<&Picture>, cx: &App) -> AnyElement {
    let colors = theme::colors(cx);
    let path = image.path.clone();
    let (width, height) = (image.width as f32, image.height as f32);
    let (selector, content) = match picture {
        Some(Picture::Problem(problem)) => {
            return div()
                .my(px(8.))
                .p(px(16.))
                .border_1()
                .border_dashed()
                .border_color(colors.muted)
                .debug_selector(|| "preview-image-problem".into())
                .child(text!(
                    id = "problem",
                    format!("The image cannot be shown: {problem}.")
                ))
                .into_any_element();
        }
        Some(Picture::Shown(picture)) => ("preview-image", Some(picture.clone())),
        Some(Picture::Loading(_)) | None => ("preview-image-loading", None),
    };
    div()
        .my(px(8.))
        .w_full()
        .max_w(px(width.min(WIDEST_IMAGE)))
        .border_1()
        .border_color(colors.muted)
        .child(
            div()
                .id(SharedString::from(path.clone()))
                .role(Role::Image)
                .aria_label(path)
                .debug_selector(move || selector.into())
                .w_full()
                .aspect_ratio(width / height)
                .children(
                    content.map(|picture| img(picture).size_full().object_fit(ObjectFit::Fill)),
                ),
        )
        .into_any_element()
}
