//! Redacting: marking areas of an image, and replacing or removing captured text. Nothing that
//! is stored changes before the user has confirmed it.

use std::{cell::Cell, rc::Rc};

use demonstral_engine::{CapturedText, Screenshot};
use demonstral_model::{AssetId, EventId};
use demonstral_policy::{MaskedArea, RedactionRefused, TextRedaction};
use demonstral_storage::Removal;
use gpui::{
    AnyElement, Bounds, Canvas, Context, CursorStyle, Div, Entity, FocusHandle, Focusable,
    FontWeight, KeyBinding, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, PromptButton,
    PromptLevel, Role, Subscription, Window, actions, canvas, div, prelude::*, px, relative, rgba,
    text,
};

use super::{Picture, Review, Side, evidence, evidence::Fact};
use crate::{
    text_input::{Edited, TextInput},
    theme::{self, TOKENS},
    ui,
    workspace::Back,
};

actions!(
    redaction,
    [
        MoveLeft, MoveRight, MoveUp, MoveDown, Narrower, Wider, Shorter, Taller, RemoveArea,
    ]
);

pub fn key_bindings() -> impl IntoIterator<Item = KeyBinding> {
    let area = Some("RedactionArea || Annotation");
    [
        KeyBinding::new("left", MoveLeft, area),
        KeyBinding::new("right", MoveRight, area),
        KeyBinding::new("up", MoveUp, area),
        KeyBinding::new("down", MoveDown, area),
        KeyBinding::new("shift-left", Narrower, area),
        KeyBinding::new("shift-right", Wider, area),
        KeyBinding::new("shift-up", Shorter, area),
        KeyBinding::new("shift-down", Taller, area),
        KeyBinding::new("backspace", RemoveArea, area),
        KeyBinding::new("delete", RemoveArea, area),
    ]
}

/// What a key press moves or resizes an area by, in points on the recorded screen.
pub(super) const NUDGE: f32 = 4.;
/// Smallest side of an area, in points on the recorded screen. Less is a click, not a drag.
pub(super) const SMALLEST: f32 = 4.;
/// Side of the square at each corner that resizes an area.
const HANDLE: Pixels = px(12.);
/// Lets the user still see what they are covering. What is applied is solid.
const DRAFT_FILL: u32 = 0x0000_0099;

const NOT_COPIES: &str = "This cannot be undone. It does not remove copies in backups, or traces \
                          that disk forensics could recover.";

/// An area in pixels of the image. While it is dragged, the sides can be the wrong way round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Which sides follow the pointer. All of them to move an area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sides {
    pub left: bool,
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
}

impl Sides {
    pub const ALL: Self = Self {
        left: true,
        top: true,
        right: true,
        bottom: true,
    };

    pub fn corner(is_left: bool, is_top: bool) -> Self {
        Self {
            left: is_left,
            top: is_top,
            right: !is_left,
            bottom: !is_top,
        }
    }
}

impl Rect {
    /// Moves some sides, but never out of an image of this size.
    pub fn drag(self, sides: Sides, (x, y): (f32, f32), (width, height): (f32, f32)) -> Self {
        if sides == Sides::ALL {
            let rect = self.upright();
            let x = x.clamp(-rect.left, (width - rect.right).max(-rect.left));
            let y = y.clamp(-rect.top, (height - rect.bottom).max(-rect.top));
            return Self {
                left: self.left + x,
                top: self.top + y,
                right: self.right + x,
                bottom: self.bottom + y,
            };
        }
        let across = |side: f32, moves| {
            if moves {
                (side + x).clamp(0., width)
            } else {
                side
            }
        };
        let down = |side: f32, moves| {
            if moves {
                (side + y).clamp(0., height)
            } else {
                side
            }
        };
        Self {
            left: across(self.left, sides.left),
            top: down(self.top, sides.top),
            right: across(self.right, sides.right),
            bottom: down(self.bottom, sides.bottom),
        }
    }

    pub fn upright(self) -> Self {
        Self {
            left: self.left.min(self.right),
            top: self.top.min(self.bottom),
            right: self.left.max(self.right),
            bottom: self.top.max(self.bottom),
        }
    }

    pub fn is_at_least(self, side: f32) -> bool {
        let rect = self.upright();
        rect.right - rect.left >= side && rect.bottom - rect.top >= side
    }

    /// Every pixel it touches, even in part.
    fn masked(self) -> MaskedArea {
        let rect = self.upright();
        let (x, y) = (rect.left.floor() as u32, rect.top.floor() as u32);
        MaskedArea {
            x,
            y,
            width: rect.right.ceil() as u32 - x,
            height: rect.bottom.ceil() as u32 - y,
        }
    }
}

struct Area {
    rect: Rect,
    focus: FocusHandle,
}

struct Drag {
    area: usize,
    sides: Sides,
    /// Where it began, in pixels of the image.
    from: (f32, f32),
    original: Rect,
    is_new: bool,
}

/// Areas marked on one image that are not applied yet. Only in memory.
pub struct Draft {
    pub asset: AssetId,
    pub side: Side,
    /// Of the image, in pixels.
    size: (f32, f32),
    scale: f32,
    areas: Vec<Area>,
    /// Of the button that adds one.
    add_focus: FocusHandle,
    /// The one that was used or had the focus last.
    selected: usize,
    /// Of the area that has the focus, once that was dealt with. Not that of `selected`, which
    /// stays while a button has the focus.
    followed: Option<FocusHandle>,
    drag: Option<Drag>,
    /// Where the image was last drawn.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Draft {
    fn pixel_at(&self, place: Point<Pixels>) -> (f32, f32) {
        pixel_at(place, self.bounds.get(), self.size)
    }
}

/// The pixel under a place in the window, of an image of this size that is drawn there. Outside
/// the image if the place is.
pub(super) fn pixel_at(
    place: Point<Pixels>,
    bounds: Bounds<Pixels>,
    size: (f32, f32),
) -> (f32, f32) {
    let (width, height) = (
        bounds.size.width.max(px(1.)),
        bounds.size.height.max(px(1.)),
    );
    (
        (place.x - bounds.left()) / width * size.0,
        (place.y - bounds.top()) / height * size.1,
    )
}

/// A captured text that is being replaced or removed.
pub struct TextEdit {
    event: EventId,
    which: CapturedText,
    input: Entity<TextInput>,
    _edits: Subscription,
}

// What the user does.
impl Review {
    /// Whether areas are marked that are neither applied nor cancelled.
    pub fn has_marked_areas(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|draft| !draft.areas.is_empty())
    }

    /// Whether an image is being redacted or annotated, which gets all the room.
    pub(super) fn is_on_image(&self) -> bool {
        self.draft.is_some() || self.annotating.is_some()
    }

    pub fn cancel_redaction(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        cx.notify();
    }

    fn start_redaction(
        &mut self,
        side: Side,
        screenshot: Screenshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The button that was used is gone. This is what the keyboard needs next.
        let add_focus = cx.focus_handle().tab_stop(true);
        window.focus(&add_focus, cx);
        self.text_edit = None;
        self.annotating = None;
        self.draft = Some(Draft {
            asset: screenshot.asset,
            side,
            size: (screenshot.width as f32, screenshot.height as f32),
            scale: screenshot.mapping.scale as f32,
            areas: Vec::new(),
            add_focus,
            selected: 0,
            followed: None,
            drag: None,
            bounds: Rc::default(),
        });
        cx.notify();
    }

    /// Adds an area in the middle, for use without a pointer.
    fn add_area(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let (width, height) = draft.size;
        // Not exactly on top of the one before.
        let shift = (draft.areas.len() % 5) as f32 * 0.05;
        let (left, top) = (width * (0.35 + shift), height * (0.4 + shift));
        let rect = Rect {
            left,
            top,
            right: left + width * 0.3,
            bottom: top + height * 0.15,
        };
        let focus = cx.focus_handle().tab_stop(true);
        window.focus(&focus, cx);
        draft.selected = draft.areas.len();
        // Shown here, also after a click on the button. Twice would scroll too far.
        draft.followed = Some(focus.clone());
        draft.areas.push(Area { rect, focus });
        let added = draft.selected;
        self.show_area(added, window);
        cx.notify();
    }

    fn remove_area(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        if index >= draft.areas.len() {
            return;
        }
        draft.drag = None;
        draft.areas.remove(index);
        draft.selected = index.min(draft.areas.len().saturating_sub(1));
        match draft.areas.get(draft.selected) {
            Some(area) => window.focus(&area.focus, cx),
            None => window.focus(&draft.add_focus, cx),
        }
        cx.notify();
    }

    /// Selects the area that got the focus, and scrolls it into view if the keyboard did that.
    pub(super) fn follow_area(&mut self, window: &mut Window) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let mut areas = draft.areas.iter();
        let focused = areas.position(|area| area.focus.is_focused(window));
        let focus = focused.map(|index| draft.areas[index].focus.clone());
        if draft.followed == focus {
            return;
        }
        draft.followed = focus;
        if let Some(index) = focused {
            draft.selected = index;
            // Scrolling on a click would move the area away from under the pointer.
            if window.last_input_was_keyboard() {
                self.show_area(index, window);
            }
        }
    }

    fn show_area(&self, index: usize, window: &mut Window) {
        if let Some(draft) = &self.draft
            && let Some(area) = draft.areas.get(index)
        {
            self.show_on_image(draft.bounds.get(), draft.size, area.rect, window);
        }
    }

    /// Moves some sides of an area by steps.
    fn nudge(
        &mut self,
        index: usize,
        sides: Sides,
        steps: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let step = NUDGE * draft.scale;
        let by = (steps.0 * step, steps.1 * step);
        if let Some(area) = draft.areas.get_mut(index) {
            let rect = area.rect.drag(sides, by, draft.size);
            // Also keeps it from turning inside out.
            if rect.right - rect.left >= step && rect.bottom - rect.top >= step {
                area.rect = rect;
            }
        }
        self.show_area(index, window);
        cx.notify();
    }

    /// The button went down on an area, or on the image, which starts a new one.
    fn start_drag(
        &mut self,
        on: Option<(usize, Sides)>,
        place: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Otherwise what is behind it would get the focus.
        window.prevent_default();
        cx.stop_propagation();
        let Some(draft) = &mut self.draft else {
            return;
        };
        let from = draft.pixel_at(place);
        let (area, sides) = on.unwrap_or_else(|| {
            let rect = Rect {
                left: from.0,
                top: from.1,
                right: from.0,
                bottom: from.1,
            };
            let focus = cx.focus_handle().tab_stop(true);
            draft.areas.push(Area { rect, focus });
            (draft.areas.len() - 1, Sides::corner(false, false))
        });
        draft.selected = area;
        draft.drag = Some(Drag {
            area,
            sides,
            from,
            original: draft.areas[area].rect,
            is_new: on.is_none(),
        });
        window.focus(&draft.areas[area].focus, cx);
        cx.notify();
    }

    fn drag_to(&mut self, place: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let (x, y) = draft.pixel_at(place);
        if let Some(drag) = &draft.drag {
            let by = (x - drag.from.0, y - drag.from.1);
            draft.areas[drag.area].rect = drag.original.drag(drag.sides, by, draft.size);
            cx.notify();
        }
    }

    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let Some(drag) = draft.drag.take() else {
            return;
        };
        let area = &mut draft.areas[drag.area];
        if area.rect.is_at_least(SMALLEST * draft.scale) {
            area.rect = area.rect.upright();
        } else if drag.is_new {
            self.remove_area(drag.area, window, cx);
        } else {
            area.rect = drag.original;
        }
        cx.notify();
    }

    fn confirm_redaction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const APPLY: usize = 1;
        let Some(asset) = self.draft.as_ref().map(|draft| draft.asset) else {
            return;
        };
        if !self.has_marked_areas() {
            return;
        }
        // macOS presses the first button for Return, so that is the harmless one.
        let answer = window.prompt(
            PromptLevel::Warning,
            "Apply redaction permanently?",
            Some(&format!(
                "The marked areas become solid black in every step that uses this image, and \
                 the original image is deleted from Demonstral's storage. {NOT_COPIES} Other \
                 images can show the same information, so check them too."
            )),
            &[
                PromptButton::cancel("Cancel"),
                PromptButton::new("Apply redaction"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(APPLY) {
                this.update_in(cx, |this, window, cx| {
                    this.apply_redaction(asset, window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Shows the covered image at once, and replaces the original in storage in the background.
    /// If that fails, it is reported and tried again like any other unsaved change.
    fn apply_redaction(&mut self, asset: AssetId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Picture::Shown(original)) = self.pictures.get(&asset) else {
            return;
        };
        let original = original.clone();
        let Some(draft) = self.draft.take_if(|draft| draft.asset == asset) else {
            return;
        };
        let areas: Vec<_> = draft.areas.iter().map(|area| area.rect.masked()).collect();
        let Some((new, removal)) = self.session.redact_image(asset, areas.clone()) else {
            return;
        };
        // The new file may not be there yet.
        let covered = cx.background_spawn(async move { evidence::covered(&original, &areas) });
        let picture = self.loading(new, covered, cx);
        self.pictures.insert(new, picture);
        self.load_pictures(cx);
        self.save_removal(removal, cx);
        self.focus_evidence(window, cx);
    }

    /// Hands something that was removed here over to storage.
    pub(super) fn save_removal(&mut self, removal: Removal, cx: &mut Context<Self>) {
        self.saver
            .put_removal(self.session.workflow.clone(), removal);
        self.events_removed();
        // An older preview would still show what was removed.
        self.workflow_changed(cx);
        // A failure stays on screen until a save works.
        if self.saving == super::Saving::Saved {
            self.saving = super::Saving::Waiting;
        }
        self.save(cx).detach();
        cx.notify();
    }

    fn start_text_edit(
        &mut self,
        event: EventId,
        which: CapturedText,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| TextInput::wrapped("Replacement", "", cx));
        window.focus(&input.focus_handle(cx), cx);
        self.text_edit = Some(TextEdit {
            event,
            which,
            _edits: cx.subscribe(&input, |_, _, _: &Edited, cx| cx.notify()),
            input,
        });
        // The form opens at the end of the evidence.
        self.evidence_scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Has the focus in the evidence while a text is being replaced.
    pub(super) fn text_focus(&self, cx: &Context<Self>) -> Option<FocusHandle> {
        let edit = self.text_edit.as_ref()?;
        Some(edit.input.focus_handle(cx))
    }

    fn cancel_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text_edit = None;
        self.focus_evidence(window, cx);
        cx.notify();
    }

    /// Why the replacement cannot be used, if it cannot.
    fn text_problem(&self, cx: &Context<Self>) -> Option<&'static str> {
        let edit = self.text_edit.as_ref()?;
        let mut events = self.session.journal.events.iter();
        let original = events
            .find(|event| event.id == edit.event)
            .and_then(|event| event.text(edit.which))
            .unwrap_or_default();
        let refused = TextRedaction::new(original, edit.input.read(cx).text()).err()?;
        Some(match refused {
            RedactionRefused::Nothing => "There is no text to remove.",
            RedactionRefused::ReplacementContainsOriginal => {
                "The replacement still contains the original text."
            }
        })
    }

    fn confirm_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const APPLY: usize = 1;
        let Some(edit) = &self.text_edit else {
            return;
        };
        if self.text_problem(cx).is_some() {
            return;
        }
        let (event, which) = (edit.event, edit.which);
        let replacement = edit.input.read(cx).text().to_string();
        let (title, button) = if replacement.trim().is_empty() {
            ("Remove this text permanently?", "Remove text")
        } else {
            ("Replace this text permanently?", "Replace text")
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            title,
            Some(&format!(
                "The original is deleted from Demonstral's storage wherever it appears in this \
                 demonstration: in recorded details, in what you wrote and in its name. Every \
                 step this affects needs review again. {NOT_COPIES} Images can still show the \
                 text, and have to be redacted separately."
            )),
            &[PromptButton::cancel("Cancel"), PromptButton::new(button)],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(APPLY) {
                this.update_in(cx, |this, window, cx| {
                    let Ok(removal) = this.session.redact_text(event, which, &replacement) else {
                        return;
                    };
                    this.text_edit = None;
                    // They hold what the user wrote before, original included.
                    this.show_written_again(cx);
                    this.save_removal(removal, cx);
                    this.focus_evidence(window, cx);
                })
                .ok();
            }
        })
        .detach();
    }
}

/// A small button, for actions on one image or one detail.
pub(super) fn small(button: gpui::Stateful<Div>) -> gpui::Stateful<Div> {
    button
        .px(px(8.))
        .py(px(0.))
        .self_start()
        .text_size(px(TOKENS.type_size.caption))
}

// What is on screen.
impl Review {
    /// Starts redacting an image that is shown.
    pub(super) fn redact_button(
        &self,
        side: Side,
        screenshot: Screenshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = side.name();
        small(ui::secondary_button(
            ("redact", side as usize),
            "Redact…",
            cx,
            cx.listener(move |this, _, window, cx| {
                this.start_redaction(side, screenshot, window, cx);
            }),
        ))
        .aria_label(format!("Redact the {} image", name.to_lowercase()))
        .debug_selector(move || format!("redact-{}", name.to_lowercase()))
        .into_any_element()
    }

    /// Says what to do, and has the controls for the areas on the image below it. Keeps its height
    /// while areas are marked.
    pub(super) fn redaction_controls(&self, draft: &Draft, cx: &Context<Self>) -> AnyElement {
        const REMOVE: &str = "Remove selected area";
        let colors = theme::colors(cx);
        let count = draft.areas.len();
        let selected = draft.selected;
        let apply = if count == 0 {
            ui::unavailable_button("apply-redaction", "Apply redaction…", cx)
        } else {
            ui::primary_button(
                "apply-redaction",
                "Apply redaction…",
                cx,
                cx.listener(|this, _, window, cx| this.confirm_redaction(window, cx)),
            )
            .debug_selector(|| "apply-redaction".into())
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(text!(
                id = "how",
                "Drag on the image to mark what to cover. Drag an area to move it, or one of \
                 its corners to resize it. With the keyboard, use Add area, then the arrow keys \
                 to move it, Shift with the arrow keys to resize it, and Delete to remove it."
            ))
            .child(div().text_color(colors.muted).child(text!(
                id = "limits",
                "Demonstral cannot find all sensitive information automatically. Check every \
                 image and text yourself."
            )))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(apply)
                    .child(
                        ui::secondary_button(
                            "add-area",
                            "Add area",
                            cx,
                            cx.listener(|this, _, window, cx| this.add_area(window, cx)),
                        )
                        .track_focus(&draft.add_focus)
                        .debug_selector(|| "add-area".into()),
                    )
                    .child(if count == 0 {
                        ui::unavailable_button("remove-area", REMOVE, cx)
                    } else {
                        let remove = cx.listener(move |this, _, window, cx| {
                            this.remove_area(selected, window, cx);
                        });
                        ui::secondary_button("remove-area", REMOVE, cx, remove)
                            .aria_label(format!("{REMOVE}, area {}", selected + 1))
                            .debug_selector(|| "remove-area".into())
                    })
                    .child(
                        ui::secondary_button(
                            "cancel-redaction",
                            "Cancel",
                            cx,
                            cx.listener(|this, _, window, cx| {
                                this.cancel_redaction(cx);
                                this.focus_evidence(window, cx);
                            }),
                        )
                        .debug_selector(|| "cancel-redaction".into()),
                    ),
            )
            .into_any_element()
    }

    /// How many areas are marked. Below the image, because a text that changes above it could
    /// move it away from under the pointer.
    pub(super) fn redaction_status(&self, draft: &Draft) -> Div {
        let count = draft.areas.len();
        let status = match count {
            0 => "No area marked yet.".into(),
            1 => "1 area marked, not applied. The stored image is unchanged.".into(),
            _ => format!("{count} areas marked, not applied. The stored image is unchanged."),
        };
        div()
            .font_weight(FontWeight::BOLD)
            .child(text!(id = "status", status))
    }

    /// The marked areas, on top of the image that fills the parent element.
    pub(super) fn marked_areas(&self, draft: &Draft, cx: &Context<Self>) -> Div {
        let tracker = pointer_tracker(
            draft.bounds.clone(),
            |this, place, _, cx| this.drag_to(place, cx),
            Self::end_drag,
            cx,
        );
        let areas = draft.areas.iter().enumerate();
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.start_drag(None, event.position, window, cx);
                }),
            )
            .child(tracker)
            .children(areas.map(|(index, area)| self.marked_area(draft, index, area, cx)))
    }

    fn marked_area(
        &self,
        draft: &Draft,
        index: usize,
        area: &Area,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let rect = area.rect.upright();
        let (width, height) = draft.size;
        let is_selected = index == draft.selected;
        let nudge = |sides, steps| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.nudge(index, sides, steps, window, cx);
            }
        };
        let corner = Sides::corner(false, false);
        let corner_handle = |is_left: bool, is_top: bool| {
            let sides = Sides::corner(is_left, is_top);
            let name = match (is_left, is_top) {
                (true, true) => "top-left",
                (false, true) => "top-right",
                (true, false) => "bottom-left",
                (false, false) => "bottom-right",
            };
            handle(is_left, is_top, cx)
                .debug_selector(move || format!("area-{index}-{name}"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        this.start_drag(Some((index, sides)), event.position, window, cx);
                    }),
                )
        };
        let element = div()
            .id(("area", index))
            .role(Role::Group)
            .aria_label(format!(
                "Area {} of {}, {:.0} by {:.0} pixels at {:.0}, {:.0}, not applied",
                index + 1,
                draft.areas.len(),
                rect.right - rect.left,
                rect.bottom - rect.top,
                rect.left,
                rect.top
            ))
            .key_context("RedactionArea")
            .track_focus(&area.focus)
            .debug_selector(move || format!("area-{index}"))
            .absolute()
            .left(relative(rect.left / width))
            .top(relative(rect.top / height))
            .w(relative((rect.right - rect.left) / width))
            .h(relative((rect.bottom - rect.top) / height))
            .bg(rgba(DRAFT_FILL))
            .border_color(colors.link)
            .map(|area| {
                if is_selected {
                    area.border_2()
                } else {
                    area.border_1()
                }
            })
            .focus_visible({
                let ring = ui::image_focus_ring(cx);
                move |style| style.shadow(ring)
            })
            .cursor(CursorStyle::OpenHand)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.start_drag(Some((index, Sides::ALL)), event.position, window, cx);
                }),
            )
            .child(
                // Readable on any image, because the area is dark.
                div()
                    .absolute()
                    .left(HANDLE)
                    .top(HANDLE)
                    .text_color(gpui::white())
                    .text_size(px(TOKENS.type_size.caption))
                    .font_weight(FontWeight::BOLD)
                    .whitespace_nowrap()
                    .child(text!(id = "number", format!("{}", index + 1))),
            )
            .children(
                [(true, true), (false, true), (true, false), (false, false)]
                    .map(|(is_left, is_top)| corner_handle(is_left, is_top)),
            );
        let element = on_key::<MoveLeft>(element, nudge(Sides::ALL, (-1., 0.)), cx);
        let element = on_key::<MoveRight>(element, nudge(Sides::ALL, (1., 0.)), cx);
        let element = on_key::<MoveUp>(element, nudge(Sides::ALL, (0., -1.)), cx);
        let element = on_key::<MoveDown>(element, nudge(Sides::ALL, (0., 1.)), cx);
        let element = on_key::<Narrower>(element, nudge(corner, (-1., 0.)), cx);
        let element = on_key::<Wider>(element, nudge(corner, (1., 0.)), cx);
        let element = on_key::<Shorter>(element, nudge(corner, (0., -1.)), cx);
        let element = on_key::<Taller>(element, nudge(corner, (0., 1.)), cx);
        element
            .on_action(cx.listener(move |this, _: &RemoveArea, window, cx| {
                this.remove_area(index, window, cx);
            }))
            .into_any_element()
    }

    /// Starts replacing or removing the text of a recorded detail, if it is a captured one.
    pub(super) fn redact_text_button(
        &self,
        event: EventId,
        fact: &Fact,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let which = fact.captured?;
        if self.is_on_image() || self.text_edit_of(event, which).is_some() {
            return None;
        }
        let name = fact.name.to_lowercase();
        let button = small(ui::secondary_button(
            "redact-text",
            "Redact…",
            cx,
            cx.listener(move |this, _, window, cx| {
                this.start_text_edit(event, which, window, cx);
            }),
        ))
        .aria_label(format!("Redact the {name} text"))
        .debug_selector(move || format!("redact-text-{name}"));
        Some(button.into_any_element())
    }

    fn text_edit_of(&self, event: EventId, which: CapturedText) -> Option<&TextEdit> {
        let edit = self.text_edit.as_ref();
        edit.filter(|edit| (edit.event, edit.which) == (event, which))
    }

    /// The form to replace or remove the text of a recorded detail, while that is open.
    pub(super) fn text_form(
        &self,
        event: EventId,
        fact: &Fact,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let edit = self.text_edit_of(event, fact.captured?)?;
        let colors = theme::colors(cx);
        let problem = self.text_problem(cx);
        let label = if edit.input.read(cx).text().trim().is_empty() {
            "Remove text…"
        } else {
            "Replace text…"
        };
        let apply = if problem.is_some() {
            ui::unavailable_button("apply-text", label, cx)
        } else {
            let apply = cx.listener(|this, _, window, cx| this.confirm_text(window, cx));
            ui::secondary_button("apply-text", label, cx, apply)
                .debug_selector(|| "apply-text".into())
        };
        let form = div()
            .id("text-form")
            // Escape closes this first, and only then leaves the screen.
            .on_action(cx.listener(|this, _: &Back, window, cx| {
                this.cancel_text_edit(window, cx);
            }))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .border_1()
            .border_color(colors.muted)
            .rounded(px(TOKENS.radius.control))
            .child(div().font_weight(FontWeight::BOLD).child(text!(
                id = "label",
                "Replacement (leave empty to remove the text)"
            )))
            .child(
                div()
                    .debug_selector(|| "field-replacement".into())
                    .child(edit.input.clone()),
            )
            .children(problem.map(|problem| text!(id = "problem", format!("! {problem}"))))
            .child(div().text_color(colors.muted).child(text!(
                id = "scope",
                "This applies wherever the text appears in this demonstration, and is permanent. \
                 A replacement is marked as human-provided."
            )))
            .child(
                div().flex().flex_wrap().gap(px(12.)).child(apply).child(
                    ui::secondary_button(
                        "cancel-text",
                        "Cancel",
                        cx,
                        cx.listener(|this, _, window, cx| this.cancel_text_edit(window, cx)),
                    )
                    .debug_selector(|| "cancel-text".into()),
                ),
            );
        Some(form.into_any_element())
    }
}

/// Follows the pointer while something on an image is dragged, and remembers in `bounds` where the
/// image is. The pointer can leave the image meanwhile, so this listens to the whole window.
pub(super) fn pointer_tracker(
    bounds: Rc<Cell<Bounds<Pixels>>>,
    moved: impl Fn(&mut Review, Point<Pixels>, &mut Window, &mut Context<Review>) + 'static,
    ended: impl Fn(&mut Review, &mut Window, &mut Context<Review>) + 'static,
    cx: &Context<Review>,
) -> Canvas<()> {
    let this = cx.entity();
    canvas(
        move |place, _, _| bounds.set(place),
        move |_, (), window, _| {
            let review = this.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase.bubble() {
                    review.update(cx, |this, cx| moved(this, event.position, window, cx));
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase.bubble() && event.button == MouseButton::Left {
                    this.update(cx, |this, cx| ended(this, window, cx));
                }
            });
        },
    )
    .absolute()
    .size_full()
}

/// The square at a corner of an area that resizes it. Inside the area, so that it can be reached
/// at the edge of the image too.
pub(super) fn handle(is_left: bool, is_top: bool, cx: &Context<Review>) -> Div {
    let colors = theme::colors(cx);
    let handle = div()
        .absolute()
        .size(HANDLE)
        .bg(colors.background)
        .border_2()
        .border_color(colors.link)
        .cursor(if is_left == is_top {
            CursorStyle::ResizeUpLeftDownRight
        } else {
            CursorStyle::ResizeUpRightDownLeft
        });
    let handle = if is_left {
        handle.left(px(0.))
    } else {
        handle.right(px(0.))
    };
    if is_top {
        handle.top(px(0.))
    } else {
        handle.bottom(px(0.))
    }
}

pub(super) fn on_key<A: gpui::Action>(
    element: gpui::Stateful<Div>,
    act: impl Fn(&mut Review, &mut Window, &mut Context<Review>) + 'static,
    cx: &Context<Review>,
) -> gpui::Stateful<Div> {
    element.on_action(cx.listener(move |this, _: &A, window, cx| act(this, window, cx)))
}

#[cfg(test)]
impl Review {
    pub fn mark_two_areas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let image = self
            .selected()
            .and_then(|(_, step)| self.image(step, Side::Before));
        let image = *image.as_ref().and_then(|image| image.screenshot()).unwrap();
        self.start_redaction(Side::Before, image, window, cx);
        self.add_area(window, cx);
        self.add_area(window, cx);
        self.nudge(0, Sides::ALL, (-20., -10.), window, cx);
    }

    pub fn redact_first_label(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let event = self.session.journal.events[0].id;
        self.start_text_edit(event, CapturedText::Label, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (100., 50.);
    const RECT: Rect = Rect {
        left: 10.,
        top: 10.,
        right: 30.,
        bottom: 20.,
    };

    fn sides(rect: Rect) -> [f32; 4] {
        [rect.left, rect.top, rect.right, rect.bottom]
    }

    #[test]
    fn a_moved_area_keeps_its_size_and_stays_in_the_image() {
        let moved = |by| sides(RECT.drag(Sides::ALL, by, SIZE));
        assert_eq!(moved((5., -5.)), [15., 5., 35., 15.]);
        assert_eq!(moved((500., 500.)), [80., 40., 100., 50.]);
        assert_eq!(moved((-500., -500.)), [0., 0., 20., 10.]);
    }

    #[test]
    fn a_corner_can_be_dragged_past_the_opposite_one() {
        let corner = Sides::corner(true, false);
        let dragged = RECT.drag(corner, (30., -500.), SIZE);
        assert_eq!(sides(dragged), [40., 10., 30., 0.]);
        assert_eq!(sides(dragged.upright()), [30., 0., 40., 10.]);
        assert!(dragged.is_at_least(10.) && !dragged.is_at_least(11.));
    }

    #[test]
    fn a_pixel_that_is_only_partly_marked_is_covered() {
        let rect = Rect {
            left: 1.9,
            top: 2.,
            right: 3.1,
            bottom: 4.,
        };
        let expected = MaskedArea {
            x: 1,
            y: 2,
            width: 3,
            height: 2,
        };
        assert_eq!(rect.masked(), expected);
    }
}
