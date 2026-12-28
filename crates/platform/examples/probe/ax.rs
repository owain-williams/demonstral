//! Accessibility lookups. Needs the Accessibility permission.
//!
//! Only the attributes in [`Attribute`] can be read. `AXValue` and `AXSelectedText`, which
//! hold what a field contains, are deliberately not among them.

use std::{ffi::c_void, ptr, ptr::NonNull, sync::mpsc::Sender};

use objc2_application_services::{AXError, AXObserver, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFRetained, CFRunLoop, CFString, CFType, CGPoint, CGRect, CGSize, ConcreteType,
    kCFRunLoopDefaultMode,
};

/// Longest wait for a reply from the other app, in seconds.
const TIMEOUT: f32 = 1.0;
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
    pub const ALL: [Self; 10] = [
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

pub const NOTIFICATIONS: [&str; 5] = [
    "AXFocusedUIElementChanged",
    "AXFocusedWindowChanged",
    "AXWindowCreated",
    "AXSheetCreated",
    "AXMenuOpened",
];

#[derive(Clone, PartialEq)]
pub struct Element(CFRetained<AXUIElement>);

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
        let element = unsafe { AXUIElement::new_application(pid) };
        unsafe { element.set_messaging_timeout(TIMEOUT) };
        Self(element)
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
        self.copy::<AXUIElement>(attribute).map(Self)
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
        Ok(Self(unsafe { CFRetained::from_raw(found) }))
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

    /// This application's window with the given frame. There is no public call from a window
    /// ID to an element, so anything but exactly one match is `None`.
    pub fn window_with_frame(&self, frame: CGRect) -> Option<Self> {
        let windows = self.copy::<CFArray>(Attribute::Windows).ok()?;
        // SAFETY: AXWindows is an array of elements.
        let windows = unsafe { windows.cast_unchecked::<AXUIElement>() };
        let mut matching = windows
            .iter()
            .map(Self)
            .filter(|window| window.frame() == Some(frame));
        let window = matching.next()?;
        matching.next().is_none().then_some(window)
    }
}

/// Subscribes on the current run loop; names of received notifications go to `sender`.
/// Returns the observer, which must be kept, and the notifications that were refused.
pub fn observe(
    pid: i32,
    application: &Element,
    sender: Sender<String>,
) -> Result<(CFRetained<AXObserver>, Vec<&'static str>), AXError> {
    unsafe extern "C-unwind" fn received(
        _: NonNull<AXObserver>,
        _: NonNull<AXUIElement>,
        name: NonNull<CFString>,
        sender: *mut c_void,
    ) {
        // SAFETY: `sender` is the leaked pointer registered below.
        let sender = unsafe { &*sender.cast::<Sender<String>>() };
        let _ = sender.send(unsafe { name.as_ref() }.to_string());
    }

    let mut observer: *mut AXObserver = ptr::null_mut();
    // SAFETY: on success the call stores an observer that we own.
    let status = unsafe { AXObserver::create(pid, Some(received), NonNull::from(&mut observer)) };
    if status != AXError::Success {
        return Err(status);
    }
    let observer = NonNull::new(observer).ok_or(AXError::Failure)?;
    let observer = unsafe { CFRetained::from_raw(observer) };

    // Leaked, because the observer lives until the probe exits.
    let sender: *mut Sender<String> = Box::into_raw(Box::new(sender));
    let refused = NOTIFICATIONS
        .into_iter()
        .filter(|name| {
            let name = CFString::from_static_str(name);
            let status = unsafe { observer.add_notification(&application.0, &name, sender.cast()) };
            status != AXError::Success
        })
        .collect();
    let source = unsafe { observer.run_loop_source() };
    let run_loop = CFRunLoop::current().ok_or(AXError::Failure)?;
    run_loop.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
    Ok((observer, refused))
}
