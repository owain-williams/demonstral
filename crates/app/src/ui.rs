//! Small elements shared by every screen.

use std::time::SystemTime;

use demonstral_engine::{IncompleteCause, PauseReason, SessionState, SuspendReason};
use demonstral_platform::AppWindow;
use gpui::{
    App, BoxShadow, ClickEvent, Div, ElementId, FocusHandle, FontWeight, Role, SharedString,
    Stateful, Window, div, point, prelude::*, px, relative, text,
};

use crate::theme::{self, TOKENS};

/// The main action on a screen. There should be at most one.
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let colors = theme::colors(cx);
    button(id, label, cx, on_click)
        .bg(colors.primary)
        .border_color(colors.primary)
        .text_color(colors.primary_foreground)
        .font_weight(FontWeight::BOLD)
}

pub fn secondary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    // Brand borders are decorative; a control's edge needs more contrast.
    button(id, label, cx, on_click).border_color(theme::colors(cx).muted)
}

/// Stands in for an action that is not possible now. Say why next to it. With the same ID as the
/// button it stands in for, it keeps the focus of that, but Tab passes it by. If that button tracks
/// a focus handle, this has to track the same one, see `passed_by`.
pub fn unavailable_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let colors = theme::colors(cx);
    let label = label.into();
    let ring = focus_ring(cx);
    div()
        .id(id)
        .role(Role::Button)
        .focusable()
        .tab_stop(false)
        .focus_visible(move |style| style.shadow(ring))
        // GPUI cannot mark a control as disabled for VoiceOver.
        .aria_label(format!("{label}, unavailable"))
        .flex_none()
        .px(px(16.))
        .py(px(8.))
        .border_1()
        .border_dashed()
        .border_color(colors.muted)
        .rounded(px(TOKENS.radius.control))
        .text_color(colors.muted)
        .cursor_not_allowed()
        .child(label)
}

fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    let ring = focus_ring(cx);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_stop(true)
        .flex_none()
        .px(px(16.))
        .py(px(8.))
        .border_1()
        .rounded(px(TOKENS.radius.control))
        .cursor_pointer()
        .focus_visible(move |style| style.shadow(ring))
        .on_click(on_click)
        .child(label)
}

/// The same focus, for a control that Tab passes by for now. That stays with the focus, so the
/// button that takes the control's place has to track `reached` again.
pub fn passed_by(focus: &FocusHandle) -> FocusHandle {
    focus.clone().tab_stop(false)
}

/// The same focus, for a control that Tab reaches.
pub fn reached(focus: &FocusHandle) -> FocusHandle {
    focus.clone().tab_stop(true)
}

/// An outline that takes no space, so focusing a control never moves anything.
pub fn focus_ring(cx: &App) -> Vec<BoxShadow> {
    let colors = theme::colors(cx);
    // A gap in the background colour keeps the ring visible against any button.
    [(colors.link, 4.), (colors.background, 2.)]
        .map(|(color, spread)| BoxShadow {
            color: color.into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(spread),
            inset: false,
        })
        .into()
}

/// The same outline inside the edges of what has the focus, for where something around it cuts off
/// the outside.
pub fn inner_focus_ring(cx: &App) -> Vec<BoxShadow> {
    let colors = theme::colors(cx);
    // The link colour at the edge, and a line inside it that sets it off from what is there.
    [(colors.background, 5.), (colors.link, 3.)]
        .map(|(color, spread)| BoxShadow {
            color: color.into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(spread),
            inset: true,
        })
        .into()
}

/// For what is on an image, which cuts off whatever is outside its edges.
pub fn image_focus_ring(cx: &App) -> Vec<BoxShadow> {
    let mut ring = focus_ring(cx);
    ring.extend(inner_focus_ring(cx));
    ring
}

pub fn heading(
    id: impl Into<ElementId>,
    level: usize,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label = label.into();
    let size = match level {
        1 => TOKENS.type_size.heading,
        _ => TOKENS.type_size.subhead,
    };
    div()
        .id(id)
        .role(Role::Heading)
        .aria_level(level)
        .aria_label(label.clone())
        .font_family(TOKENS.font.display.family.clone())
        .font_weight(FontWeight::BOLD)
        .text_size(px(size))
        .line_height(relative(1.25))
        .child(label)
}

/// A message the user should not miss, led by a word that says what kind it is.
pub fn notice(
    id: impl Into<ElementId>,
    lead: impl Into<SharedString>,
    message: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let colors = theme::colors(cx);
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(16.))
        .bg(colors.surface)
        .border_1()
        .border_color(colors.muted)
        .rounded(px(TOKENS.radius.panel))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .child(text!(id = "lead", lead.into())),
        )
        .child(text!(id = "message", message.into()))
}

pub fn state_label(state: SessionState) -> &'static str {
    match state {
        SessionState::Draft => "Draft",
        SessionState::Ready => "Ready to record",
        SessionState::Recording => "Recording",
        SessionState::Paused(PauseReason::Manual) => "Paused",
        SessionState::Paused(PauseReason::Suspended(_)) => "Suspended",
        SessionState::Stopping => "Stopping",
        SessionState::Review => "In review",
        SessionState::Completed => "Completed",
        SessionState::Interrupted => "Interrupted",
    }
}

/// Why Demonstral stopped capturing by itself, and what gets it going again.
pub fn suspend_reason(reason: SuspendReason) -> &'static str {
    match reason {
        SuspendReason::OutsideScope => {
            "Another window is active. Recording resumes when you return to a chosen window."
        }
        SuspendReason::UnknownWindow => {
            "A menu or window is open that may not belong to a chosen window. Recording \
             resumes when only a chosen window is in use."
        }
        SuspendReason::PermissionLost => {
            "A macOS permission was turned off. Turn it on again in System Settings, then press \
             Resume."
        }
        SuspendReason::WindowClosed => {
            "The window you were recording has closed. If you chose others, go to one of them and \
             press Resume. Otherwise press Stop to keep what was recorded."
        }
        SuspendReason::SecureField => {
            "A password field is in use. Leave the field, then press Resume."
        }
        SuspendReason::SecureInput => {
            "An app has turned on secure keyboard entry, as password prompts do. Once it is off, \
             press Resume."
        }
        SuspendReason::PolicyUnavailable => {
            "Demonstral could not check that it is safe to record. Press Resume to try again."
        }
    }
}

/// Completes "Interactions may be missing, because …".
pub fn incomplete_cause(cause: IncompleteCause) -> &'static str {
    match cause {
        IncompleteCause::QueueFull => "too much happened at once",
        IncompleteCause::ObserverStopped => "macOS stopped reporting mouse input",
        IncompleteCause::NotInTime => {
            "recording paused or stopped before something could be checked"
        }
        IncompleteCause::CheckFailed => {
            "Demonstral could not check that something was safe to record"
        }
    }
}

/// Local date and time, such as "28 Dec 2026, 14:05".
pub fn format_time(time: SystemTime) -> String {
    jiff::Timestamp::try_from(time).map_or_else(
        |_| "Unknown date".into(),
        |timestamp| {
            timestamp
                .to_zoned(jiff::tz::TimeZone::system())
                .strftime("%-d %b %Y, %H:%M")
                .to_string()
        },
    )
}

/// Whole seconds, such as "4:05" or "1:02:03".
pub fn format_duration(ms: u64) -> String {
    let seconds = ms / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// To a tenth of a second, such as "4:05.3", for telling apart what happened in quick
/// succession.
pub fn format_moment(ms: u64) -> String {
    format!("{}.{}", format_duration(ms), ms % 1000 / 100)
}

pub fn window_title(window: &AppWindow) -> SharedString {
    title_or_untitled(window.title.clone())
}

pub fn title_or_untitled(title: Option<String>) -> SharedString {
    title.unwrap_or_else(|| "Untitled window".into()).into()
}

/// Decimal units, as Finder shows them.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut size = bytes as f64 / 1000.;
    let mut unit = 0;
    // 999.95 would round up to "1000.0".
    while size >= 999.95 && unit + 1 < UNITS.len() {
        size /= 1000.;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_readable() {
        assert_eq!(format_duration(999), "0:00");
        assert_eq!(format_duration(245_000), "4:05");
        assert_eq!(format_duration(3_723_000), "1:02:03");
        assert_eq!(format_moment(245_390), "4:05.3");
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(format_size(0), "0 bytes");
        assert_eq!(format_size(999), "999 bytes");
        assert_eq!(format_size(1000), "1.0 KB");
        assert_eq!(format_size(999_999), "1.0 MB");
        assert_eq!(format_size(12_340_000), "12.3 MB");
    }
}
