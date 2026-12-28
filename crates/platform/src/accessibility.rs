//! Accessibility lookups. Needs the Accessibility permission.
//!
//! Only the attributes in [`Attribute`] can be read. `AXValue` and `AXSelectedText`, which
//! hold what a field contains, are deliberately not among them.

use std::{ptr, ptr::NonNull};

use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize, ConcreteType,
};

/// Longest wait for a reply from the other app, in seconds. Short, because a recording
/// goes on while its checks wait.
const TIMEOUT: f32 = 0.25;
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
}

impl Attribute {
    #[cfg(test)]
    const ALL: [Self; 10] = [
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
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Element(CFRetained<AXUIElement>);

// SAFETY: an element is an immutable reference to something in another process. Core
// Foundation counts references atomically, and calls on it are messages to that process.
unsafe impl Send for Element {}

/// Whether an element holds a secure value. `Unknown` must be treated as unsafe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Secure {
    Yes,
    No,
    Unknown,
}

impl Element {
    pub fn application(pid: i32) -> Self {
        // SAFETY: any pid is accepted; calls on a dead one return an error.
        Self::new(unsafe { AXUIElement::new_application(pid) })
    }

    /// Stands for whatever is in front, of any app.
    pub fn system_wide() -> Self {
        // SAFETY: takes no arguments and has no preconditions.
        Self::new(unsafe { AXUIElement::new_system_wide() })
    }

    /// The process this belongs to.
    pub fn pid(&self) -> Result<i32, AXError> {
        let mut pid = 0;
        // SAFETY: the call only writes the number.
        match unsafe { self.0.pid(NonNull::from(&mut pid)) } {
            AXError::Success => Ok(pid),
            error => Err(error),
        }
    }

    /// The timeout applies to one element only, so every new one needs it.
    fn new(element: CFRetained<AXUIElement>) -> Self {
        // SAFETY: the element is valid and the timeout is positive.
        unsafe { element.set_messaging_timeout(TIMEOUT) };
        Self(element)
    }

    pub fn raw(&self) -> &AXUIElement {
        &self.0
    }

    fn copy<T: ConcreteType>(&self, attribute: Attribute) -> Result<CFRetained<T>, AXError> {
        let name = CFString::from_static_str(attribute.name());
        let mut value: *const CFType = ptr::null();
        // SAFETY: on success the call stores a value that we own.
        let status = unsafe {
            self.0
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
        self.copy::<AXUIElement>(attribute).map(Self::new)
    }

    /// In global points, with the origin at the top left of the main display.
    pub fn frame(&self) -> Option<CGRect> {
        let (mut origin, mut size) = (CGPoint::default(), CGSize::default());
        let position = self.copy::<AXValue>(Attribute::Position).ok()?;
        let extent = self.copy::<AXValue>(Attribute::Size).ok()?;
        // SAFETY: each pointer has the type named beside it.
        let read = unsafe {
            position.value(AXValueType::CGPoint, NonNull::from(&mut origin).cast())
                && extent.value(AXValueType::CGSize, NonNull::from(&mut size).cast())
        };
        read.then_some(CGRect { origin, size })
    }

    /// The deepest element of this application at a point.
    pub fn at(&self, point: CGPoint) -> Result<Self, AXError> {
        let mut found: *const AXUIElement = ptr::null();
        // SAFETY: on success the call stores an element that we own.
        let status = unsafe {
            self.0.copy_element_at_position(
                point.x as f32,
                point.y as f32,
                NonNull::from(&mut found),
            )
        };
        if status != AXError::Success {
            return Err(status);
        }
        let found = NonNull::new(found.cast_mut()).ok_or(AXError::NoValue)?;
        Ok(Self::new(unsafe { CFRetained::from_raw(found) }))
    }

    pub fn secure(&self) -> Secure {
        match self.text(Attribute::Subrole) {
            Ok(subrole) if subrole == "AXSecureTextField" => Secure::Yes,
            Ok(_) | Err(AXError::NoValue | AXError::AttributeUnsupported) => Secure::No,
            Err(_) => Secure::Unknown,
        }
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

    /// This application's windows, including minimised ones.
    pub fn windows(&self) -> Result<Vec<Self>, AXError> {
        let windows = self.copy::<CFArray>(Attribute::Windows)?;
        // SAFETY: AXWindows is an array of elements.
        let windows = unsafe { windows.cast_unchecked::<AXUIElement>() };
        Ok(windows.iter().map(Self::new).collect())
    }

    /// This application's window with the given frame. There is no public call from a window
    /// ID to an element, so anything but exactly one match is `None`.
    pub fn window_with_frame(&self, frame: CGRect) -> Option<Self> {
        let mut matching = self
            .windows()
            .ok()?
            .into_iter()
            .filter(|window| window.frame() == Some(frame));
        let window = matching.next()?;
        matching.next().is_none().then_some(window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
