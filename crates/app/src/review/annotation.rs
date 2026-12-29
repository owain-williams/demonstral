//! Annotating: highlights, arrows, labels and a crop on top of an image, which itself stays as it
//! was captured. Every change is saved like any other edit, and can be undone.

use std::{cell::Cell, rc::Rc, sync::Arc};

use demonstral_engine::Screenshot;
use demonstral_exporter::{label_area, label_fits, unknown_letters, visible_area};
use demonstral_model::{AnnotationId, Annotations, Area, AssetId, Kind, Mark, Spot};
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, Div, Entity, FocusHandle, Focusable, FontWeight,
    MouseButton, MouseDownEvent, Pixels, Point, RenderImage, Role, Subscription, Task, Window, div,
    prelude::*, px, relative, rgba, text,
};

use super::{
    Picture, Review, Side, evidence,
    redaction::{
        MoveDown, MoveLeft, MoveRight, MoveUp, NUDGE, Narrower, Rect, RemoveArea, SMALLEST,
        Shorter, Sides, Taller, Wider, handle, on_key, pixel_at, pointer_tracker, small,
    },
};
use crate::{
    text_input::{Edited, TextInput},
    theme::{self, TOKENS},
    ui,
};

/// Smallest side of a crop, in points on the recorded screen, so that something can be seen.
const SMALLEST_CROP: f32 = 24.;
/// Over what is outside the crop, which is still there to be brought back.
const OUTSIDE_FILL: u32 = 0x0000_0099;
/// How far around an arrow it can be grabbed.
const REACH: Pixels = px(8.);

/// The annotations of one image while the user works on them.
pub struct Annotating {
    asset: AssetId,
    pub side: Side,
    /// Of the image, in pixels.
    size: (u32, u32),
    scale: f64,
    selected: Option<AnnotationId>,
    /// Of the annotation that has the focus, once that was dealt with. Not that of `selected`,
    /// which stays while a button has the focus.
    followed: Option<FocusHandle>,
    /// Of the first control.
    done_focus: FocusHandle,
    crop_focus: FocusHandle,
    /// Of each mark, in their order.
    focus: Vec<FocusHandle>,
    /// The text of the selected annotation, if it is a label.
    label: Option<LabelInput>,
    drag: Option<Drag>,
    /// Where the image was last drawn.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

struct LabelInput {
    input: Entity<TextInput>,
    _edits: Subscription,
}

struct Drag {
    id: AnnotationId,
    sides: Sides,
    /// Where it began, in pixels of the image.
    from: (f32, f32),
    original: Rect,
    /// What the annotations will be if the button is released here.
    result: Option<Annotations>,
}

impl Annotating {
    fn focus_of(&self, id: AnnotationId) -> Option<&FocusHandle> {
        match id {
            AnnotationId::Crop => Some(&self.crop_focus),
            AnnotationId::Mark(index) => self.focus.get(index),
        }
    }

    fn image_size(&self) -> (f32, f32) {
        (self.size.0 as f32, self.size.1 as f32)
    }

    /// Changes the size of an annotation, if it is still large enough then, or moves it.
    fn dragged(
        &self,
        all: &Annotations,
        id: AnnotationId,
        original: Rect,
        sides: Sides,
        by: (f32, f32),
    ) -> Option<Annotations> {
        let rect = original.drag(sides, by, self.image_size());
        let mut all = all.clone();
        if sides != Sides::ALL
            && !is_large_enough(&all, id, rect, self.scale as f32, self.image_size())
        {
            return None;
        }
        place(&mut all, id, rect);
        Some(all)
    }
}

/// How an image is drawn.
#[derive(Clone, PartialEq)]
struct Look {
    annotations: Annotations,
    /// While annotating, what is outside the crop is there too.
    is_whole: bool,
}

/// An image with its annotations.
#[derive(Default)]
pub struct Drawn {
    done: Option<(Look, Result<Arc<RenderImage>, &'static str>)>,
    /// Dropping it cancels drawing.
    drawing: Option<Task<()>>,
}

impl Drawn {
    /// GPUI keeps images on the GPU until told otherwise.
    pub fn discard(self, cx: &mut App) {
        if let Some((_, Ok(image))) = self.done {
            cx.drop_image(image, None);
        }
    }
}

fn rect_of(area: Area) -> Rect {
    Rect {
        left: area.x as f32,
        top: area.y as f32,
        right: area.right() as f32,
        bottom: area.bottom() as f32,
    }
}

fn area_of(rect: Rect) -> Area {
    let rect = rect.upright();
    let (x, y) = (rect.left.round() as u32, rect.top.round() as u32);
    Area {
        x,
        y,
        width: rect.right.round() as u32 - x,
        height: rect.bottom.round() as u32 - y,
    }
}

/// Where an annotation is. An arrow goes from the left and top side to the right and bottom one,
/// which can be the wrong way round.
fn find(all: &Annotations, id: AnnotationId, size: (u32, u32), scale: f64) -> Option<Rect> {
    let AnnotationId::Mark(index) = id else {
        return all.crop.map(rect_of);
    };
    Some(match all.marks.get(index)? {
        Mark::Highlight(area) => rect_of(*area),
        Mark::Arrow { from, to } => Rect {
            left: from.x as f32,
            top: from.y as f32,
            right: to.x as f32,
            bottom: to.y as f32,
        },
        Mark::Label { at, text } => rect_of(label_area(*at, text, visible_area(size, all)?, scale)),
    })
}

/// Puts an annotation where `find` will find it.
fn place(all: &mut Annotations, id: AnnotationId, rect: Rect) {
    let spot = |x: f32, y: f32| Spot {
        x: x.round() as u32,
        y: y.round() as u32,
    };
    match id {
        AnnotationId::Crop => all.crop = Some(area_of(rect)),
        AnnotationId::Mark(index) => match all.marks.get_mut(index) {
            Some(Mark::Highlight(area)) => *area = area_of(rect),
            Some(Mark::Arrow { from, to }) => {
                *from = spot(rect.left, rect.top);
                *to = spot(rect.right, rect.bottom);
            }
            Some(Mark::Label { at, .. }) => *at = spot(rect.left, rect.top),
            None => {}
        },
    }
}

fn is_large_enough(
    all: &Annotations,
    id: AnnotationId,
    rect: Rect,
    scale: f32,
    size: (f32, f32),
) -> bool {
    let mark = match id {
        AnnotationId::Crop => return rect.is_at_least(smallest_crop(size, scale)),
        AnnotationId::Mark(index) => all.marks.get(index),
    };
    match mark {
        Some(Mark::Highlight(_)) => rect.is_at_least(SMALLEST * scale),
        Some(Mark::Arrow { .. }) => {
            (rect.right - rect.left).hypot(rect.bottom - rect.top) >= SMALLEST * scale
        }
        // Its text decides how large it is.
        Some(Mark::Label { .. }) => true,
        None => false,
    }
}

fn cuts_label(all: &Annotations, size: (u32, u32), scale: f64) -> bool {
    // Without anything visible there is no image either, which is said instead.
    visible_area(size, all)
        .is_some_and(|visible| all.texts().any(|text| !label_fits(text, visible, scale)))
}

/// Smallest side of a crop, in pixels. A small image can be cropped to all of it.
fn smallest_crop(size: (f32, f32), scale: f32) -> f32 {
    (SMALLEST_CROP * scale).min(size.0).min(size.1)
}

/// A little less than the whole image, if that is large enough.
fn first_crop(size: (f32, f32), scale: f32) -> Area {
    let smallest = smallest_crop(size, scale).ceil();
    let (width, height) = ((size.0 * 0.8).max(smallest), (size.1 * 0.8).max(smallest));
    let (left, top) = ((size.0 - width) / 2., (size.1 - height) / 2.);
    area_of(Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

/// Where the mark with this index begins: in the middle of what is visible, but not exactly on top
/// of the one before, and large enough to be changed.
fn first_place(visible: Area, index: usize, scale: f32) -> Rect {
    let shift = (index % 5) as f32 * 0.05;
    let smallest = (SMALLEST * scale).ceil();
    // Where it begins and ends, along one side of what is visible.
    let along = |start: u32, length: u32, from: f32, part: f32| {
        let (start, length) = (start as f32, length as f32);
        let extent = (length * part).max(smallest).min(length);
        let begin = (length * (from + shift)).min(length - extent);
        (start + begin, start + begin + extent)
    };
    let (left, right) = along(visible.x, visible.width, 0.35, 0.3);
    let (top, bottom) = along(visible.y, visible.height, 0.4, 0.15);
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

/// Follows the caption of an image. Empty if nothing is drawn on it.
pub fn summary(annotations: &Annotations) -> String {
    let mut summary = String::new();
    if annotations.crop.is_some() {
        summary.push_str(" Cropped by you.");
    }
    let marks = annotations.marks.iter().filter_map(|mark| match mark {
        Mark::Highlight(_) => Some("highlight".into()),
        Mark::Arrow { .. } => Some("arrow".into()),
        Mark::Label { text, .. } if text.is_empty() => None,
        Mark::Label { text, .. } => Some(format!("label “{text}”")),
    });
    let marks: Vec<String> = marks.collect();
    if !marks.is_empty() {
        summary.push_str(&format!(" Added by you: {}.", marks.join(", ")));
    }
    summary
}

// Showing images with their annotations.
impl Review {
    /// What is drawn on an image, also during a drag. `None` if nothing is.
    pub(super) fn annotations(&self, asset: AssetId) -> Option<Annotations> {
        let annotating = self.annotating.as_ref();
        let drag = annotating
            .filter(|annotating| annotating.asset == asset)
            .and_then(|annotating| annotating.drag.as_ref());
        match drag.and_then(|drag| drag.result.as_ref()) {
            Some(result) => Some(result.clone()),
            None => self.session.workflow.annotations(asset).cloned(),
        }
    }

    /// Whether an image has a label with more text than there is room for.
    pub(super) fn cuts_label(&self, screenshot: &Screenshot) -> bool {
        let size = (screenshot.width, screenshot.height);
        self.annotations(screenshot.asset)
            .is_some_and(|all| cuts_label(&all, size, screenshot.mapping.scale))
    }

    /// How an image has to be drawn. `None` if that is as it was captured.
    fn look(&self, asset: AssetId) -> Option<Look> {
        // The areas to redact are marked on the image itself.
        if self.draft.is_some() {
            return None;
        }
        let annotations = self.annotations(asset)?;
        let is_whole = self
            .annotating
            .as_ref()
            .is_some_and(|annotating| annotating.asset == asset);
        Some(Look {
            annotations,
            is_whole,
        })
    }

    /// An image as it has to be shown now, or why it cannot be. `None` while it is being loaded or
    /// drawn: an earlier look could show what was cropped, or be taken for what is exported.
    pub(super) fn view(&self, asset: AssetId) -> Option<Result<Arc<RenderImage>, &'static str>> {
        let captured = match self.pictures.get(&asset)? {
            Picture::Loading(_) => return None,
            Picture::Problem(problem) => return Some(Err(problem)),
            Picture::Shown(image) => image,
        };
        let Some(look) = self.look(asset) else {
            return Some(Ok(captured.clone()));
        };
        let done = self
            .drawn
            .get(&asset)
            .and_then(|drawn| drawn.done.as_ref())
            .filter(|(done, _)| *done == look || (look.is_whole && done.is_whole));
        match done {
            Some((_, result)) => Some(result.clone()),
            // Better than nothing for a moment. It follows shortly.
            None if look.is_whole => Some(Ok(captured.clone())),
            None => None,
        }
    }

    /// Draws every image on screen that does not look as it should, in the background. While one
    /// is being drawn, further changes wait, so that dragging shows as many steps as there is time
    /// for.
    pub(super) fn draw_annotations(&mut self, cx: &mut Context<Self>) {
        let pictures = &self.pictures;
        let gone = self
            .drawn
            .extract_if(|asset, _| !pictures.contains_key(asset));
        for (_, drawn) in gone {
            drawn.discard(cx);
        }
        for screenshot in self.screenshots() {
            let asset = screenshot.asset;
            let Some(Picture::Shown(captured)) = self.pictures.get(&asset) else {
                continue;
            };
            let captured = captured.clone();
            let Some(look) = self.look(asset) else {
                // While redacting, it is only not needed for now.
                if self.draft.is_none()
                    && let Some(drawn) = self.drawn.remove(&asset)
                {
                    drawn.discard(cx);
                }
                continue;
            };
            let drawn = self.drawn.entry(asset).or_default();
            let is_done = matches!(&drawn.done, Some((done, _)) if *done == look);
            if is_done || drawn.drawing.is_some() {
                continue;
            }
            let draw = cx.background_spawn(async move {
                let scale = screenshot.mapping.scale;
                let image = evidence::annotated(&captured, &look.annotations, scale, look.is_whole);
                (look, image)
            });
            drawn.drawing = Some(cx.spawn(async move |this, cx| {
                let done = draw.await;
                this.update(cx, |this, cx| {
                    if let Some(drawn) = this.drawn.get_mut(&asset) {
                        drawn.drawing = None;
                        let earlier = drawn.done.replace(done);
                        if let Some((_, Ok(image))) = earlier {
                            cx.drop_image(image, None);
                        }
                    }
                    // Rendering starts the next one, if it changed meanwhile.
                    cx.notify();
                })
                .ok();
            }));
        }
    }
}

// What the user does.
impl Review {
    fn start_annotating(
        &mut self,
        side: Side,
        screenshot: Screenshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The button that was used is gone. This is inside the editor, so Escape closes only that.
        let done_focus = cx.focus_handle().tab_stop(true);
        window.focus(&done_focus, cx);
        self.text_edit = None;
        self.draft = None;
        self.annotating = Some(Annotating {
            asset: screenshot.asset,
            side,
            size: (screenshot.width, screenshot.height),
            scale: screenshot.mapping.scale,
            selected: None,
            followed: None,
            done_focus,
            crop_focus: cx.focus_handle().tab_stop(true),
            focus: Vec::new(),
            label: None,
            drag: None,
            bounds: Rc::default(),
        });
        self.show_annotations_again(cx);
        cx.notify();
    }

    pub(super) fn stop_annotating(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.annotating = None;
        self.session.history.end_typing();
        self.focus_evidence(window, cx);
        cx.notify();
    }

    /// Follows a change that was not made here, such as undoing one.
    pub(super) fn show_annotations_again(&mut self, cx: &mut Context<Self>) {
        let Some(annotating) = &self.annotating else {
            return;
        };
        let shown = self
            .selected()
            .and_then(|(_, step)| self.image(step, annotating.side));
        let asset = shown.and_then(|image| Some(image.screenshot()?.asset));
        if asset != Some(annotating.asset) {
            self.annotating = None;
            return;
        }
        let annotations = self.session.workflow.annotations(annotating.asset);
        let marks = annotations.map_or(0, |all| all.marks.len());
        let has_crop = annotations.is_some_and(|all| all.crop.is_some());
        let Some(annotating) = &mut self.annotating else {
            return;
        };
        annotating.drag = None;
        annotating
            .focus
            .resize_with(marks, || cx.focus_handle().tab_stop(true));
        let selected = annotating.selected.filter(|id| match id {
            AnnotationId::Crop => has_crop,
            AnnotationId::Mark(index) => *index < marks,
        });
        self.select_annotation(selected, cx);
    }

    /// Also makes the field for its text anew.
    fn select_annotation(&mut self, id: Option<AnnotationId>, cx: &mut Context<Self>) {
        let Some(annotating) = &mut self.annotating else {
            return;
        };
        annotating.selected = id;
        annotating.label = None;
        let Some(AnnotationId::Mark(index)) = id else {
            return;
        };
        let annotations = self.session.workflow.annotations(annotating.asset);
        let mark = annotations.and_then(|all| all.marks.get(index));
        let Some(Mark::Label { text, .. }) = mark else {
            return;
        };
        let input = cx.new(|cx| TextInput::with_text("Label text", text, cx));
        let edits = cx.subscribe(&input, move |this, input, _: &Edited, cx| {
            let written = input.read(cx).text().to_string();
            this.adjust(AnnotationId::Mark(index), cx, |all| {
                if let Some(Mark::Label { text, .. }) = all.marks.get_mut(index) {
                    *text = written;
                }
            });
        });
        annotating.label = Some(LabelInput {
            input,
            _edits: edits,
        });
    }

    /// Selects the annotation that got the focus, and scrolls it into view if the keyboard did
    /// that.
    pub(super) fn follow_annotation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(annotating) = &mut self.annotating else {
            return;
        };
        let marks = (0..annotating.focus.len()).map(AnnotationId::Mark);
        let focused = marks.chain([AnnotationId::Crop]).find(|id| {
            let focus = annotating.focus_of(*id);
            focus.is_some_and(|focus| focus.is_focused(window))
        });
        let focus = focused.and_then(|id| annotating.focus_of(id)).cloned();
        if annotating.followed == focus {
            return;
        }
        annotating.followed = focus;
        if focused.is_none() {
            return;
        }
        if focused != annotating.selected {
            self.select_annotation(focused, cx);
        }
        // Scrolling on a click would move it away from under the pointer.
        if window.last_input_was_keyboard() {
            self.show_annotation(focused, window);
        }
    }

    /// Scrolls it into view.
    fn show_annotation(&self, id: Option<AnnotationId>, window: &mut Window) {
        let Some((annotating, id)) = self.annotating.as_ref().zip(id) else {
            return;
        };
        let all = self.session.workflow.annotations(annotating.asset);
        let rect = all.and_then(|all| find(all, id, annotating.size, annotating.scale));
        if let Some(rect) = rect {
            self.show_on_image(
                annotating.bounds.get(),
                annotating.image_size(),
                rect,
                window,
            );
        }
    }

    /// Whether the user is typing in a label.
    pub(super) fn is_in_annotation_label(&self, window: &Window, cx: &App) -> bool {
        let annotating = self.annotating.as_ref();
        let label = annotating.and_then(|annotating| annotating.label.as_ref());
        label.is_some_and(|label| label.input.focus_handle(cx).is_focused(window))
    }

    /// Where the keyboard goes on while annotating.
    pub(super) fn annotation_focus(&self, prefers_label: bool, cx: &App) -> Option<FocusHandle> {
        let annotating = self.annotating.as_ref()?;
        if let Some(label) = annotating.label.as_ref().filter(|_| prefers_label) {
            return Some(label.input.focus_handle(cx));
        }
        let selected = annotating.selected.and_then(|id| annotating.focus_of(id));
        Some(selected.unwrap_or(&annotating.done_focus).clone())
    }

    fn change_annotations(
        &mut self,
        kind: impl FnOnce(AssetId) -> Kind,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Annotations),
    ) {
        let step = self.editor.as_ref().map(|editor| editor.step);
        let Some(asset) = self.annotating.as_ref().map(|annotating| annotating.asset) else {
            return;
        };
        if self.session.annotate(asset, kind(asset), step, edit) {
            self.changed(cx);
        }
    }

    /// A change that goes on with the one before it.
    fn adjust(
        &mut self,
        id: AnnotationId,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Annotations),
    ) {
        self.change_annotations(|asset| Kind::Adjusting(asset, id), cx, edit);
    }

    /// Adds a mark in the middle of what is visible. `make` gets the place for it.
    fn add_mark(
        &mut self,
        make: impl FnOnce(Rect) -> Mark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(annotating) = &self.annotating else {
            return;
        };
        let annotations = self.session.workflow.annotations(annotating.asset);
        let all = annotations.cloned().unwrap_or_default();
        // Without anything visible, it can be anywhere.
        let (width, height) = annotating.size;
        let visible = visible_area(annotating.size, &all).unwrap_or(Area {
            x: 0,
            y: 0,
            width,
            height,
        });
        let index = all.marks.len();
        let mark = make(first_place(visible, index, annotating.scale as f32));
        let is_label = matches!(mark, Mark::Label { .. });
        self.change_annotations(|_| Kind::Annotation, cx, |all| all.marks.push(mark));
        if let Some(annotating) = &mut self.annotating {
            annotating.selected = Some(AnnotationId::Mark(index));
        }
        self.show_annotations_again(cx);
        if !is_label {
            self.show_annotation(Some(AnnotationId::Mark(index)), window);
            // Twice would scroll too far.
            if let Some(annotating) = &mut self.annotating {
                annotating.followed = annotating.focus.get(index).cloned();
            }
        }
        // There is nothing to a label before its text is written.
        if let Some(focus) = self.annotation_focus(is_label, cx) {
            window.focus(&focus, cx);
        }
    }

    /// Selects the crop. Without one, starts with a little less than the whole image.
    fn crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(annotating) = &mut self.annotating else {
            return;
        };
        annotating.selected = Some(AnnotationId::Crop);
        let crop = first_crop(annotating.image_size(), annotating.scale as f32);
        // Too small to be cropped any further.
        if crop.width == 0 || crop.height == 0 {
            return;
        }
        self.change_annotations(
            |_| Kind::Annotation,
            cx,
            |all| {
                all.crop.get_or_insert(crop);
            },
        );
        self.show_annotations_again(cx);
        if let Some(focus) = self.annotation_focus(false, cx) {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn remove_annotation(&mut self, id: AnnotationId, window: &mut Window, cx: &mut Context<Self>) {
        self.change_annotations(
            |_| Kind::Annotation,
            cx,
            |all| match id {
                AnnotationId::Crop => all.crop = None,
                AnnotationId::Mark(index) if index < all.marks.len() => {
                    all.marks.remove(index);
                }
                AnnotationId::Mark(_) => {}
            },
        );
        let Some(annotating) = &mut self.annotating else {
            return;
        };
        annotating.selected = None;
        // The others keep theirs.
        if let AnnotationId::Mark(index) = id
            && index < annotating.focus.len()
        {
            annotating.focus.remove(index);
            // The one that has its place now, or the one before it.
            let last = annotating.focus.len().checked_sub(1);
            annotating.selected = last.map(|last| AnnotationId::Mark(index.min(last)));
        }
        self.show_annotations_again(cx);
        if let Some(focus) = self.annotation_focus(false, cx) {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// Moves some sides of an annotation by steps.
    fn nudge_annotation(
        &mut self,
        id: AnnotationId,
        sides: Sides,
        steps: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(annotating) = &self.annotating else {
            return;
        };
        let Some(all) = self.session.workflow.annotations(annotating.asset) else {
            return;
        };
        let Some(rect) = find(all, id, annotating.size, annotating.scale) else {
            return;
        };
        let step = NUDGE * annotating.scale as f32;
        let by = (steps.0 * step, steps.1 * step);
        // An arrow can point anywhere, but an area must not turn inside out.
        let is_area = !is_arrow(all, id) && sides != Sides::ALL;
        let moved = rect.drag(sides, by, annotating.image_size());
        if is_area && (moved.right <= moved.left || moved.bottom <= moved.top) {
            return;
        }
        if let Some(new) = annotating.dragged(all, id, rect, sides, by) {
            self.adjust(id, cx, |all| *all = new);
        }
        self.show_annotation(Some(id), window);
    }

    fn start_annotation_drag(
        &mut self,
        (id, sides): (AnnotationId, Sides),
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Otherwise what is behind it would get the focus.
        window.prevent_default();
        cx.stop_propagation();
        let Some(annotating) = &mut self.annotating else {
            return;
        };
        let Some(all) = self.session.workflow.annotations(annotating.asset) else {
            return;
        };
        let Some(original) = find(all, id, annotating.size, annotating.scale) else {
            return;
        };
        annotating.drag = Some(Drag {
            id,
            sides,
            from: pixel_at(at, annotating.bounds.get(), annotating.image_size()),
            original,
            result: None,
        });
        if let Some(focus) = annotating.focus_of(id) {
            window.focus(focus, cx);
        }
        cx.notify();
    }

    fn drag_annotation_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(annotating) = &self.annotating else {
            return;
        };
        let Some(drag) = &annotating.drag else {
            return;
        };
        let Some(all) = self.session.workflow.annotations(annotating.asset) else {
            return;
        };
        let (x, y) = pixel_at(at, annotating.bounds.get(), annotating.image_size());
        let by = (x - drag.from.0, y - drag.from.1);
        // Keeps the last size that was large enough.
        let result = annotating.dragged(all, drag.id, drag.original, drag.sides, by);
        if let Some(result) = result
            && let Some(drag) = self.annotating.as_mut().and_then(|a| a.drag.as_mut())
        {
            drag.result = Some(result);
            cx.notify();
        }
    }

    fn end_annotation_drag(&mut self, cx: &mut Context<Self>) {
        let drag = self.annotating.as_mut().and_then(|a| a.drag.take());
        if let Some(result) = drag.and_then(|drag| drag.result) {
            self.change_annotations(|_| Kind::Annotation, cx, |all| *all = result);
        }
        cx.notify();
    }
}

fn is_arrow(all: &Annotations, id: AnnotationId) -> bool {
    let AnnotationId::Mark(index) = id else {
        return false;
    };
    matches!(all.marks.get(index), Some(Mark::Arrow { .. }))
}

// What is on screen.
impl Review {
    /// Starts annotating an image that is shown.
    pub(super) fn annotate_button(
        &self,
        side: Side,
        screenshot: Screenshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = side.name().to_lowercase();
        small(ui::secondary_button(
            ("annotate", side as usize),
            "Annotate",
            cx,
            cx.listener(move |this, _, window, cx| {
                this.start_annotating(side, screenshot, window, cx);
            }),
        ))
        .aria_label(format!("Annotate the {name} image"))
        .debug_selector(move || format!("annotate-{name}"))
        .into_any_element()
    }

    /// Says what to do, and has the controls for what is on the image below it. Keeps its height,
    /// so that the image never moves away from under the pointer.
    pub(super) fn annotation_controls(
        &self,
        annotating: &Annotating,
        cx: &Context<Self>,
    ) -> AnyElement {
        const REMOVE: &str = "Remove selected";
        let colors = theme::colors(cx);
        let done = cx.listener(|this, _, window, cx| this.stop_annotating(window, cx));
        let highlight = cx.listener(|this, _, window, cx| {
            this.add_mark(|place| Mark::Highlight(area_of(place)), window, cx);
        });
        let arrow = cx.listener(|this, _, window, cx| {
            let arrow = |place: Rect| {
                let Area { x, y, .. } = area_of(place);
                Mark::Arrow {
                    from: Spot { x, y },
                    to: Spot {
                        x: place.right.round() as u32,
                        y: place.bottom.round() as u32,
                    },
                }
            };
            this.add_mark(arrow, window, cx);
        });
        let label = cx.listener(|this, _, window, cx| {
            let label = |place: Rect| {
                let Area { x, y, .. } = area_of(place);
                Mark::Label {
                    at: Spot { x, y },
                    text: String::new(),
                }
            };
            this.add_mark(label, window, cx);
        });
        let crop = cx.listener(|this, _, window, cx| this.crop(window, cx));
        let remove = match annotating.selected {
            Some(id) => {
                let remove = cx.listener(move |this, _, window, cx| {
                    this.remove_annotation(id, window, cx);
                });
                small(ui::secondary_button(
                    "remove-annotation",
                    REMOVE,
                    cx,
                    remove,
                ))
                .debug_selector(|| "remove-annotation".into())
            }
            None => small(ui::unavailable_button("remove-annotation", REMOVE, cx)),
        };
        let field = match &annotating.label {
            Some(label) => div()
                .flex_1()
                .min_w_0()
                .debug_selector(|| "field-label".into())
                .child(label.input.clone()),
            None => div().text_color(colors.muted).child(text!(
                id = "no-label",
                "Select a label on the image to write its text."
            )),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(text!(
                id = "how",
                "Drag to move, or drag a handle to resize. With the keyboard: Tab selects, arrow keys \
                 move, Shift with arrow keys resizes, Delete removes."
            ))
            .child(div().text_color(colors.muted).child(text!(
                id = "scope",
                "Every step with this image shows the same annotations. What is outside a crop is not \
                 exported, but stays on this Mac. To remove it for good, redact it."
            )))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        small(ui::primary_button("annotated", "Done", cx, done))
                            .track_focus(&annotating.done_focus)
                            .debug_selector(|| "annotated".into()),
                    )
                    .child(
                        small(ui::secondary_button("add-highlight", "Add highlight", cx, highlight))
                            .debug_selector(|| "add-highlight".into()),
                    )
                    .child(
                        small(ui::secondary_button("add-arrow", "Add arrow", cx, arrow))
                            .debug_selector(|| "add-arrow".into()),
                    )
                    .child(
                        small(ui::secondary_button("add-label", "Add label", cx, label))
                            .debug_selector(|| "add-label".into()),
                    )
                    .child(
                        small(ui::secondary_button("crop", "Crop", cx, crop))
                            .debug_selector(|| "crop".into()),
                    )
                    .child(remove),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    // That of the field.
                    .min_h(px(44.))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::BOLD)
                            .child(text!(id = "label", "Label text")),
                    )
                    .child(field),
            )
            .into_any_element()
    }

    /// What is on the image, and what is wrong with it. Below the image, like that of a redaction.
    pub(super) fn annotation_status(&self, annotating: &Annotating) -> Div {
        let all = self.annotations(annotating.asset).unwrap_or_default();
        let count = all.marks.len() + usize::from(all.crop.is_some());
        let status = match count {
            0 => "No annotations yet.".into(),
            1 => "1 annotation.".into(),
            _ => format!("{count} annotations."),
        };
        let mut unknown: Vec<char> = all.texts().flat_map(unknown_letters).collect();
        unknown.sort_unstable();
        unknown.dedup();
        let unknown = (!unknown.is_empty()).then(|| {
            let unknown: Vec<_> = unknown.iter().map(char::to_string).collect();
            format!(
                "! Labels cannot show {}. An empty box is drawn instead.",
                unknown.join(" ")
            )
        });
        let blank = all
            .has_blank_label()
            .then_some("! A label without text is not exported. Write its text, or remove it.");
        let cut = cuts_label(&all, annotating.size, annotating.scale).then_some(
            "! There is no room for all of the text of a label. Shorten it, or make the crop larger.",
        );
        div()
            .font_weight(FontWeight::BOLD)
            .child(text!(id = "status", status))
            .children(cut.map(|cut| {
                div()
                    .debug_selector(|| "cut-label".into())
                    .child(text!(id = "cut", cut))
            }))
            .children(blank.map(|blank| {
                div()
                    .debug_selector(|| "blank-label".into())
                    .child(text!(id = "blank", blank))
            }))
            .children(unknown.map(|unknown| {
                div()
                    .debug_selector(|| "unknown-letters".into())
                    .child(text!(id = "unknown", unknown))
            }))
    }

    /// What selects, moves and resizes the annotations, on top of the image that fills the parent
    /// element and has them drawn on it.
    pub(super) fn annotation_layer(&self, annotating: &Annotating, cx: &Context<Self>) -> Div {
        let all = self.annotations(annotating.asset).unwrap_or_default();
        let find = |id| Some((id, find(&all, id, annotating.size, annotating.scale)?));
        let mut marks: Vec<_> = (0..all.marks.len())
            .filter_map(|index| find(AnnotationId::Mark(index)))
            .collect();
        // Smaller ones on top, so that a large one never keeps the pointer from another.
        let extent = |rect: Rect| {
            let rect = rect.upright();
            (rect.right - rect.left) * (rect.bottom - rect.top)
        };
        marks.sort_by(|(_, a), (_, b)| extent(*b).total_cmp(&extent(*a)));
        let (width, height) = annotating.image_size();
        let outside = all.crop.into_iter().flat_map(|crop| {
            let crop = rect_of(crop);
            let part = |left, top, right, bottom| {
                div()
                    .absolute()
                    .left(relative(left / width))
                    .top(relative(top / height))
                    .w(relative((right - left) / width))
                    .h(relative((bottom - top) / height))
                    .bg(rgba(OUTSIDE_FILL))
            };
            [
                part(0., 0., width, crop.top),
                part(0., crop.bottom, width, height),
                part(0., crop.top, crop.left, crop.bottom),
                part(crop.right, crop.top, width, crop.bottom),
            ]
        });
        let tracker = pointer_tracker(
            annotating.bounds.clone(),
            |this, at, _, cx| this.drag_annotation_to(at, cx),
            |this, _, cx| this.end_annotation_drag(cx),
            cx,
        );
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .child(tracker)
            .children(outside)
            .children(
                find(AnnotationId::Crop)
                    .into_iter()
                    .chain(marks)
                    .map(|(id, rect)| self.annotation(annotating, &all, id, rect, cx)),
            )
            .children(self.handles(annotating, &all, cx))
    }

    fn start_on(
        id: AnnotationId,
        sides: Sides,
        cx: &Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this: &mut Self, event: &MouseDownEvent, window, cx| {
            this.start_annotation_drag((id, sides), event.position, window, cx);
        })
    }

    /// What changes the size of the selected annotation. On top of all of them, so that none keeps
    /// the pointer from it.
    fn handles(
        &self,
        annotating: &Annotating,
        all: &Annotations,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let id = annotating.selected?;
        let rect = find(all, id, annotating.size, annotating.scale)?;
        let is_arrow = is_arrow(all, id);
        let handles = match id {
            AnnotationId::Mark(index) => match all.marks.get(index)? {
                Mark::Highlight(_) => &CORNERS[..],
                Mark::Arrow { .. } => &ENDS[..],
                // Its size is that of its text.
                Mark::Label { .. } => return None,
            },
            AnnotationId::Crop => &CORNERS[..],
        };
        let handles = handles.iter().map(|(is_start_x, is_start_y, name)| {
            let sides = Sides::corner(*is_start_x, *is_start_y);
            // The start of an arrow is on the right if it points to the left.
            let is_left = *is_start_x == (rect.left <= rect.right);
            let is_top = *is_start_y == (rect.top <= rect.bottom);
            let selector = format!("{}-{name}", selector(id));
            handle(is_left, is_top, cx)
                // Around the end of an arrow, which it must not hide.
                .when(is_arrow, |handle| {
                    handle
                        .size(REACH * 2.)
                        .rounded(REACH)
                        .bg(gpui::transparent_black())
                        .cursor(CursorStyle::Crosshair)
                })
                .debug_selector(move || selector)
                .on_mouse_down(MouseButton::Left, Self::start_on(id, sides, cx))
        });
        Some(fill_rect(div(), rect, is_arrow, annotating).children(handles))
    }

    fn annotation(
        &self,
        annotating: &Annotating,
        all: &Annotations,
        id: AnnotationId,
        rect: Rect,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let is_selected = annotating.selected == Some(id);
        let mark = match id {
            AnnotationId::Crop => None,
            AnnotationId::Mark(index) => all.marks.get(index),
        };
        let selector = selector(id);
        let upright = rect.upright();
        let place = format!(
            "{:.0} by {:.0} pixels at {:.0}, {:.0}",
            upright.right - upright.left,
            upright.bottom - upright.top,
            upright.left,
            upright.top
        );
        let name = match mark {
            None => format!("Crop, {place}"),
            Some(Mark::Highlight(_)) => format!("Highlight, {place}"),
            Some(Mark::Arrow { from, to }) => {
                format!("Arrow from {}, {} to {}, {}", from.x, from.y, to.x, to.y)
            }
            Some(Mark::Label { text, .. }) if text.is_empty() => {
                format!("Label without text, {place}")
            }
            Some(Mark::Label { text, .. }) => format!("Label “{text}”, {place}"),
        };
        let is_arrow = is_arrow(all, id);
        // What is drawn on the image cannot be seen in these cases.
        let is_hidden = match mark {
            None => true,
            Some(Mark::Label { text, .. }) => text.is_empty(),
            Some(Mark::Highlight(area)) => {
                let visible = visible_area(annotating.size, all);
                visible.is_none_or(|visible| area.within(&visible).is_none())
            }
            Some(Mark::Arrow { .. }) => false,
        };
        let nudge = |sides, steps| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.nudge_annotation(id, sides, steps, window, cx);
            }
        };
        let corner = Sides::corner(false, false);
        let focus = annotating.focus_of(id).unwrap_or(&annotating.crop_focus);
        let element_id = match id {
            AnnotationId::Crop => ("crop-area", 0),
            AnnotationId::Mark(index) => ("annotation", index),
        };
        let element = div()
            .id(element_id)
            .role(Role::Group)
            .aria_label(name)
            .key_context("Annotation")
            .track_focus(focus)
            .debug_selector(move || selector)
            .map(|element| fill_rect(element, rect, is_arrow, annotating))
            .border_color(colors.link)
            .map(|element| match (is_selected, is_hidden) {
                (true, _) => element.border_2(),
                (false, true) => element.border_1(),
                (false, false) => element,
            })
            .focus_visible({
                let ring = ui::image_focus_ring(cx);
                move |style| style.shadow(ring)
            })
            .cursor(CursorStyle::OpenHand)
            .on_mouse_down(MouseButton::Left, Self::start_on(id, Sides::ALL, cx))
            // Text that is not there yet has no size of its own.
            .when(
                matches!(mark, Some(Mark::Label { text, .. }) if text.is_empty()),
                |label| {
                    label.bg(colors.background).child(
                        div()
                            .absolute()
                            .left_full()
                            .px(px(4.))
                            .bg(colors.link)
                            .text_color(colors.background)
                            .text_size(px(TOKENS.type_size.caption))
                            .whitespace_nowrap()
                            .child("Label without text"),
                    )
                },
            );
        let element = on_key::<MoveLeft>(element, nudge(Sides::ALL, (-1., 0.)), cx);
        let element = on_key::<MoveRight>(element, nudge(Sides::ALL, (1., 0.)), cx);
        let element = on_key::<MoveUp>(element, nudge(Sides::ALL, (0., -1.)), cx);
        let element = on_key::<MoveDown>(element, nudge(Sides::ALL, (0., 1.)), cx);
        // The size of a label is that of its text.
        let element = if matches!(mark, Some(Mark::Label { .. })) {
            element
        } else {
            let element = on_key::<Narrower>(element, nudge(corner, (-1., 0.)), cx);
            let element = on_key::<Wider>(element, nudge(corner, (1., 0.)), cx);
            let element = on_key::<Shorter>(element, nudge(corner, (0., -1.)), cx);
            on_key::<Taller>(element, nudge(corner, (0., 1.)), cx)
        };
        element
            .on_action(cx.listener(move |this, _: &RemoveArea, window, cx| {
                this.remove_annotation(id, window, cx);
            }))
            .into_any_element()
    }
}

fn selector(id: AnnotationId) -> String {
    match id {
        AnnotationId::Crop => "annotation-crop".into(),
        AnnotationId::Mark(index) => format!("annotation-{index}"),
    }
}

/// Puts an element where an annotation is on the image that fills its parent, or around it if it
/// is an arrow, which can be too thin to be grabbed.
fn fill_rect<E: Styled>(element: E, rect: Rect, is_arrow: bool, annotating: &Annotating) -> E {
    let rect = rect.upright();
    let (width, height) = annotating.image_size();
    element
        .absolute()
        .left(relative(rect.left / width))
        .right(relative(1. - rect.right / width))
        .top(relative(rect.top / height))
        .bottom(relative(1. - rect.bottom / height))
        .m(if is_arrow { -REACH } else { px(0.) })
}

/// Whether a handle is at the left and at the top, and what it is called.
type Handle = (bool, bool, &'static str);

const CORNERS: [Handle; 4] = [
    (true, true, "top-left"),
    (false, true, "top-right"),
    (true, false, "bottom-left"),
    (false, false, "bottom-right"),
];

/// Of an arrow that points to the bottom right.
const ENDS: [Handle; 2] = [(true, true, "start"), (false, false, "tip")];

#[cfg(test)]
impl Review {
    /// One annotation of each kind on the first image, while they are edited.
    pub fn annotate_everything(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let image = self
            .selected()
            .and_then(|(_, step)| self.image(step, Side::Before));
        let image = *image.as_ref().and_then(|image| image.screenshot()).unwrap();
        let place = |x: f32, y: f32| Spot {
            x: (image.width as f32 * x) as u32,
            y: (image.height as f32 * y) as u32,
        };
        let area = |x, y, width, height| {
            let (at, size) = (place(x, y), place(width, height));
            Area {
                x: at.x,
                y: at.y,
                width: size.x,
                height: size.y,
            }
        };
        self.start_annotating(Side::Before, image, window, cx);
        self.change_annotations(
            |_| Kind::Annotation,
            cx,
            |all| {
                all.crop = Some(area(0.1, 0.05, 0.8, 0.8));
                all.marks = vec![
                    Mark::Highlight(area(0.3, 0.3, 0.3, 0.12)),
                    Mark::Arrow {
                        from: place(0.75, 0.7),
                        to: place(0.55, 0.45),
                    },
                    Mark::Label {
                        at: place(0.55, 0.1),
                        text: "Check the amount first".into(),
                    },
                ];
            },
        );
        self.show_annotations_again(cx);
        self.select_annotation(Some(AnnotationId::Mark(2)), cx);
    }

    pub fn finish_annotating(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_annotating(window, cx);
    }

    /// The colours of an image of the selected step as it is shown now, in the order of a file.
    pub fn shown_pixels(&self, image: u64) -> Option<(u32, u32, Vec<u8>)> {
        let image = self.view(AssetId(image))?.ok()?;
        let size = image.size(0);
        let mut pixels = image.as_bytes(0)?.to_vec();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Some((size.width.0 as u32, size.height.0 as u32, pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (400, 300);

    fn all() -> Annotations {
        Annotations {
            crop: Some(Area {
                x: 100,
                y: 50,
                width: 200,
                height: 200,
            }),
            marks: vec![
                Mark::Arrow {
                    from: Spot { x: 200, y: 150 },
                    to: Spot { x: 120, y: 60 },
                },
                Mark::Label {
                    at: Spot { x: 0, y: 0 },
                    text: "Here".into(),
                },
            ],
        }
    }

    #[test]
    fn what_was_found_is_put_back_in_the_same_place() {
        for id in [AnnotationId::Crop, AnnotationId::Mark(0)] {
            let mut same = all();
            let rect = find(&same, id, SIZE, 1.).unwrap();
            place(&mut same, id, rect);
            assert_eq!(same, all());
        }
        // A label is found where it is drawn, which is inside the crop.
        let rect = find(&all(), AnnotationId::Mark(1), SIZE, 1.).unwrap();
        assert_eq!((rect.left, rect.top), (100., 50.));
    }

    #[test]
    fn what_is_added_is_large_enough_wherever_it_is() {
        for scale in [1., 1.5, 2.] {
            for (width, height) in [(400, 300), (400, 24), (24, 24), (30, 26)] {
                let points = |side: u32| (side as f32 * scale) as u32;
                let size = (points(width), points(height));
                let whole = Area {
                    x: 0,
                    y: 0,
                    width: size.0,
                    height: size.1,
                };
                let size = (size.0 as f32, size.1 as f32);
                let crop = first_crop(size, scale);
                assert_eq!(crop.within(&whole), Some(crop));
                let all = Annotations::default();
                let is_large =
                    is_large_enough(&all, AnnotationId::Crop, rect_of(crop), scale, size);
                assert!(is_large, "{crop:?} at {scale}");
                for index in 0..5 {
                    let area = area_of(first_place(crop, index, scale));
                    assert_eq!(area.within(&crop), Some(area));
                    let is_large = rect_of(area).is_at_least(SMALLEST * scale);
                    assert!(is_large, "{area:?} at {scale}");
                }
            }
        }
    }

    #[test]
    fn an_arrow_keeps_its_direction_and_stays_in_the_image() {
        let mut moved = all();
        let id = AnnotationId::Mark(0);
        let rect = find(&moved, id, SIZE, 1.).unwrap();
        let rect = rect.drag(Sides::ALL, (-500., 500.), (400., 300.));
        place(&mut moved, id, rect);
        let expected = Mark::Arrow {
            from: Spot { x: 80, y: 300 },
            to: Spot { x: 0, y: 210 },
        };
        assert_eq!(moved.marks[0], expected);
    }

    #[test]
    fn the_caption_says_what_was_added_by_whom() {
        assert_eq!(summary(&Annotations::default()), "");
        assert_eq!(
            summary(&all()),
            " Cropped by you. Added by you: arrow, label “Here”."
        );
    }
}
