//! Accessibility lookups. Needs the Accessibility permission.
//!
//! Only the attributes in [`Attribute`] can be read. `AXValue` and `AXSelectedText`, which
//! hold what a field contains, are deliberately not among them.

use std::{
    ptr,
    ptr::NonNull,
    time::{Duration, Instant},
};

use demonstral_policy::SecureFocus;
use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize, ConcreteType,
};

/// Longest wait for one reply from another app.
const TIMEOUT: Duration = Duration::from_millis(250);
/// Most parents followed from an element to its window.
const MAX_PARENTS: usize = 20;

#[derive(Clone, Copy, Debug)]
pub enum Attribute {
    Role,
    Subrole,
    Title,
    Description,
    Position,
    Size,
    Parent,
    Windows,
    FocusedWindow,
    FocusedElement,
    /// Of the whole system only.
    FocusedApplication,
}

impl Attribute {
    #[cfg(test)]
    pub const ALL: [Self; 11] = [
        Self::Role,
        Self::Subrole,
        Self::Title,
        Self::Description,
        Self::Position,
        Self::Size,
        Self::Parent,
        Self::Windows,
        Self::FocusedWindow,
        Self::FocusedElement,
        Self::FocusedApplication,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Role => "AXRole",
            Self::Subrole => "AXSubrole",
            Self::Title => "AXTitle",
            Self::Description => "AXDescription",
            Self::Position => "AXPosition",
            Self::Size => "AXSize",
            Self::Parent => "AXParent",
            Self::Windows => "AXWindows",
            Self::FocusedWindow => "AXFocusedWindow",
            Self::FocusedElement => "AXFocusedUIElement",
            Self::FocusedApplication => "AXFocusedApplication",
        }
    }
}

#[derive(Clone)]
pub struct Element {
    raw: CFRetained<AXUIElement>,
    /// When to stop asking. Elements found through this one inherit it.
    deadline: Option<Instant>,
}

impl PartialEq for Element {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}

impl Element {
    pub fn application(pid: i32) -> Self {
        // SAFETY: any pid is accepted; calls on a dead one return an error.
        Self::new(unsafe { AXUIElement::new_application(pid) }, None)
    }

    /// Stands for all apps together. Use it only to find out what has keyboard focus.
    pub fn system() -> Self {
        // SAFETY: takes no arguments and has no preconditions.
        Self::new(unsafe { AXUIElement::new_system_wide() }, None)
    }

    fn new(raw: CFRetained<AXUIElement>, deadline: Option<Instant>) -> Self {
        Self { raw, deadline }
    }

    /// The same element, which gives up with `CannotComplete` at `deadline`.
    pub fn until(&self, deadline: Instant) -> Self {
        Self::new(self.raw.clone(), Some(deadline))
    }

    pub fn raw(&self) -> &AXUIElement {
        &self.raw
    }

    /// Limits how long the next call can wait. A timeout belongs to one object, except that
    /// the one of the system element is the default for objects without their own. None of
    /// ours are used without calling this.
    fn limit_wait(&self) -> Result<(), AXError> {
        let left = self.deadline.map_or(TIMEOUT, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        // Zero would mean the system's default, which is several seconds.
        if left.is_zero() {
            return Err(AXError::CannotComplete);
        }
        // SAFETY: a valid element and a positive number.
        unsafe {
            self.raw
                .set_messaging_timeout(left.min(TIMEOUT).as_secs_f32())
        };
        Ok(())
    }

    /// The process this element belongs to. Asks no other app.
    pub fn pid(&self) -> Result<i32, AXError> {
        let mut pid = 0;
        // SAFETY: the call stores a number.
        match unsafe { self.raw.pid(NonNull::from(&mut pid)) } {
            AXError::Success => Ok(pid),
            error => Err(error),
        }
    }

    fn copy<T: ConcreteType>(&self, attribute: Attribute) -> Result<CFRetained<T>, AXError> {
        self.limit_wait()?;
        let name = CFString::from_static_str(attribute.name());
        let mut value: *const CFType = ptr::null();
        // SAFETY: on success the call stores a value that we own.
        let status = unsafe {
            self.raw
                .copy_attribute_value(&name, NonNull::from(&mut value))
        };
        if status != AXError::Success {
            return Err(status);
        }
        let value = NonNull::new(value.cast_mut()).ok_or(AXError::NoValue)?;
        unsafe { CFRetained::from_raw(value) }
            .downcast::<T>()
            .map_err(|_| AXError::Failure)
    }

    pub fn text(&self, attribute: Attribute) -> Result<String, AXError> {
        self.copy::<CFString>(attribute)
            .map(|text| text.to_string())
    }

    /// Whether macOS refuses accessibility calls, whatever the permission check says.
    pub fn is_refused(&self) -> bool {
        self.text(Attribute::Role) == Err(AXError::APIDisabled)
    }

    pub fn element(&self, attribute: Attribute) -> Result<Self, AXError> {
        self.copy::<AXUIElement>(attribute)
            .map(|raw| Self::new(raw, self.deadline))
    }

    /// In global points, with the origin at the top left of the main display.
    pub fn frame(&self) -> Result<CGRect, AXError> {
        let (mut origin, mut size) = (CGPoint::default(), CGSize::default());
        let position = self.copy::<AXValue>(Attribute::Position)?;
        let extent = self.copy::<AXValue>(Attribute::Size)?;
        // SAFETY: each pointer has the type named beside it.
        let read = unsafe {
            position.value(AXValueType::CGPoint, NonNull::from(&mut origin).cast())
                && extent.value(AXValueType::CGSize, NonNull::from(&mut size).cast())
        };
        read.then_some(CGRect { origin, size })
            .ok_or(AXError::Failure)
    }

    /// The deepest element of this application at a point.
    pub fn at(&self, point: CGPoint) -> Result<Self, AXError> {
        self.limit_wait()?;
        let mut found: *const AXUIElement = ptr::null();
        // SAFETY: on success the call stores an element that we own.
        let status = unsafe {
            self.raw.copy_element_at_position(
                point.x as f32,
                point.y as f32,
                NonNull::from(&mut found),
            )
        };
        if status != AXError::Success {
            return Err(status);
        }
        let found = NonNull::new(found.cast_mut()).ok_or(AXError::NoValue)?;
        let found = unsafe { CFRetained::from_raw(found) };
        Ok(Self::new(found, self.deadline))
    }

    /// Whether this is a secure field. `Unknown` must be treated as unsafe.
    pub fn secure(&self) -> SecureFocus {
        secure(self.text(Attribute::Subrole))
    }

    /// The window this element belongs to, found by following parents. `None` when the
    /// chain ends or fails before reaching a window.
    pub fn window(&self) -> Option<Self> {
        let mut current = self.clone();
        for _ in 0..MAX_PARENTS {
            if current.text(Attribute::Role).ok()? == "AXWindow" {
                return Some(current);
            }
            current = current.element(Attribute::Parent).ok()?;
        }
        None
    }

    /// This application's window with the given frame. There is no public call from a window
    /// ID to an element, so anything but exactly one match is `None`. Fails at the first
    /// window that does not reply, rather than waiting for each in turn.
    pub fn window_with_frame(&self, frame: CGRect) -> Result<Option<Self>, AXError> {
        let windows = self.copy::<CFArray>(Attribute::Windows)?;
        // SAFETY: AXWindows is an array of elements.
        let windows = unsafe { windows.cast_unchecked::<AXUIElement>() };
        let mut matching = Vec::new();
        for raw in windows.iter() {
            let window = Self::new(raw, self.deadline);
            match window.frame() {
                Ok(found) if found == frame => matching.push(window),
                Err(AXError::CannotComplete) => return Err(AXError::CannotComplete),
                _ => {}
            }
        }
        Ok(matching.pop().filter(|_| matching.is_empty()))
    }
}

/// What an element's subrole says about whether it is a secure field.
pub(crate) fn secure(subrole: Result<String, AXError>) -> SecureFocus {
    match subrole {
        Ok(subrole) if subrole == "AXSecureTextField" => SecureFocus::Yes,
        Ok(_) | Err(AXError::NoValue | AXError::AttributeUnsupported) => SecureFocus::No,
        Err(_) => SecureFocus::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_asked_after_the_deadline() {
        let own = Element::application(std::process::id() as i32).until(Instant::now());
        let late = Err(AXError::CannotComplete);
        assert_eq!(own.text(Attribute::Role), late);
        assert_eq!(own.frame().map(drop), late.clone().map(|_: String| ()));
        assert_eq!(own.pid(), Ok(std::process::id() as i32));
    }

    #[test]
    fn reads_no_field_contents() {
        for attribute in Attribute::ALL {
            let name = attribute.name();
            assert!(
                !name.contains("Value") && !name.contains("Selected"),
                "{name}"
            );
        }
    }
}
