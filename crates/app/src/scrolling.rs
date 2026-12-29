//! Keeps what has the keyboard focus in view, and scrolls with the keyboard. GPUI does neither for
//! a scrolling element.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, ElementId, FocusHandle, InteractiveElement, IntoElement, KeyBinding,
    Pixels, RenderOnce, ScrollHandle, Subscription, Window, actions, div, prelude::*, px,
};

actions!(
    scrolling,
    [
        ScrollUp,
        ScrollDown,
        PageUp,
        PageDown,
        ScrollToTop,
        ScrollToEnd
    ]
);

const CONTEXT: &str = "Scrolls";
/// What an arrow key scrolls by.
const LINE: Pixels = px(48.);
/// Kept free around what is scrolled into view, for its focus ring.
const ROOM: Pixels = px(8.);

/// What has the focus further inside and uses these keys itself comes first.
pub fn key_bindings() -> impl IntoIterator<Item = KeyBinding> {
    let context = Some(CONTEXT);
    [
        KeyBinding::new("up", ScrollUp, context),
        KeyBinding::new("down", ScrollDown, context),
        KeyBinding::new("pageup", PageUp, context),
        KeyBinding::new("pagedown", PageDown, context),
        KeyBinding::new("home", ScrollToTop, context),
        KeyBinding::new("end", ScrollToEnd, context),
    ]
}

/// Has the keyboard scroll `scroll` while the focus is anywhere in `element`.
pub fn with_keys<E: InteractiveElement>(element: E, scroll: &ScrollHandle) -> E {
    let by = |distance: fn(Pixels) -> Pixels| {
        let scroll = scroll.clone();
        move |window: &mut Window| {
            scroll_by(&scroll, distance(scroll.bounds().size.height), window);
        }
    };
    let (up, down) = (by(|_| LINE), by(|_| -LINE));
    let (page_up, page_down) = (by(|height| height * 0.8), by(|height| height * -0.8));
    let (top, end) = (by(|_| Pixels::MAX), by(|_| -Pixels::MAX));
    element
        .key_context(CONTEXT)
        .on_action(move |_: &ScrollUp, window, _| up(window))
        .on_action(move |_: &ScrollDown, window, _| down(window))
        .on_action(move |_: &PageUp, window, _| page_up(window))
        .on_action(move |_: &PageDown, window, _| page_down(window))
        .on_action(move |_: &ScrollToTop, window, _| top(window))
        .on_action(move |_: &ScrollToEnd, window, _| end(window))
}

/// Moves the content down, or up if this is negative, but not beyond its ends.
fn scroll_by(scroll: &ScrollHandle, by: Pixels, window: &mut Window) {
    let lowest = (-scroll.max_offset().y).min(px(0.));
    let mut offset = scroll.offset();
    offset.y = (offset.y + by).clamp(lowest, px(0.));
    scroll.set_offset(offset);
    window.refresh();
}

/// Scrolls only as far as needed to show `target`, which is a place in the window. Shows the start
/// of what does not fit.
pub fn show(scroll: &ScrollHandle, target: Bounds<Pixels>, window: &mut Window) {
    let view = scroll.bounds();
    let (above, below) = (
        view.top() + ROOM - target.top(),
        target.bottom() + ROOM - view.bottom(),
    );
    if above > px(0.) {
        scroll_by(scroll, above, window);
    } else if below > px(0.) {
        scroll_by(scroll, -below.min(-above), window);
    }
}

/// Moves the focus on after what had it is gone: to the first control in what is left around it, or
/// after that.
pub fn restore_focus(root: &FocusHandle, window: &mut Window, cx: &mut App) {
    let around = window.focus_lost_restore_target(cx);
    let around = around.unwrap_or_else(|| root.clone());
    window.focus(&around, cx);
    if !around.tab_stop {
        window.focus_next(cx);
    }
}

/// Scrolls `child` into view when the keyboard moves the focus into it, if there is a `scroll`.
pub fn follow(
    id: impl Into<ElementId>,
    scroll: Option<&ScrollHandle>,
    child: impl IntoElement,
) -> Part {
    Part {
        id: id.into(),
        scroll: scroll.cloned(),
        child: child.into_any_element(),
    }
}

/// Where the focus stays if the control that has it is removed from `child`.
pub fn region(id: impl Into<ElementId>, child: impl IntoElement) -> Part {
    follow(id, None, child)
}

#[derive(IntoElement)]
pub struct Part {
    id: ElementId,
    scroll: Option<ScrollHandle>,
    child: AnyElement,
}

struct Followed {
    focus: FocusHandle,
    /// Where it was drawn last.
    place: Rc<Cell<Bounds<Pixels>>>,
    /// Where to scroll. Can change with the size of the window.
    scroll: Option<ScrollHandle>,
    _focused: Subscription,
}

impl Followed {
    fn shown_at(&self) -> Place {
        Place {
            bounds: self.place.get(),
            scroll: self.scroll.clone(),
        }
    }
}

struct Place {
    bounds: Bounds<Pixels>,
    scroll: Option<ScrollHandle>,
}

impl Place {
    fn show(self, window: &mut Window) {
        // Scrolling on a click would move the control away from under the pointer.
        if let Some(scroll) = &self.scroll
            && window.last_input_was_keyboard()
        {
            show(scroll, self.bounds, window);
        }
    }
}

impl RenderOnce for Part {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let followed = window.use_keyed_state(self.id, cx, |window, cx| {
            let focus = cx.focus_handle();
            let focused = cx.on_focus_in(&focus, window, |this: &mut Followed, window, cx| {
                // GPUI is still drawing now, and would not draw again.
                let place = this.shown_at();
                window.defer(cx, move |window, _| place.show(window));
            });
            // The focus can have been waiting for this to be drawn, which is not reported.
            let this = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                if let Some(this) = this.upgrade()
                    && this.read(cx).focus.contains_focused(window, cx)
                {
                    this.read(cx).shown_at().show(window);
                }
            });
            Followed {
                focus,
                place: Rc::default(),
                scroll: None,
                _focused: focused,
            }
        });
        // Not an update that others would be told of, because this happens while drawing.
        let (focus, place) = followed.update(cx, |followed, _| {
            followed.scroll = self.scroll;
            (followed.focus.clone(), followed.place.clone())
        });
        div()
            .track_focus(&focus)
            .on_children_prepainted(move |children, _, _| {
                if let Some(child) = children.first() {
                    place.set(*child);
                }
            })
            .child(self.child)
    }
}
