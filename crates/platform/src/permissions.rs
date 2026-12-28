//! The macOS permissions recording needs.

use objc2_application_services::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_core_graphics::{
    CGPreflightListenEventAccess, CGPreflightScreenCaptureAccess, CGRequestListenEventAccess,
    CGRequestScreenCaptureAccess,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
    ScreenRecording,
    Accessibility,
    InputMonitoring,
}

impl Permission {
    /// Everything recording needs. `docs/capture-trial.md` says what each is used for.
    pub const ALL: [Self; 3] = [
        Self::ScreenRecording,
        Self::Accessibility,
        Self::InputMonitoring,
    ];

    /// Opens this permission's page in System Settings.
    pub fn settings_url(self) -> &'static str {
        match self {
            Self::ScreenRecording => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            Self::InputMonitoring => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
            }
        }
    }

    /// Whether macOS may keep reporting the old answer until Demonstral is reopened.
    pub fn may_need_relaunch(self) -> bool {
        match self {
            Self::ScreenRecording | Self::InputMonitoring => true,
            Self::Accessibility => false,
        }
    }
}

/// Reads the current status. Never shows a prompt.
pub fn is_granted(permission: Permission) -> bool {
    match permission {
        Permission::ScreenRecording => CGPreflightScreenCaptureAccess(),
        // SAFETY: takes no arguments and has no preconditions.
        Permission::Accessibility => unsafe { AXIsProcessTrusted() },
        Permission::InputMonitoring => CGPreflightListenEventAccess(),
    }
}

/// Asks macOS for a permission, which also adds Demonstral to the list in System Settings.
/// macOS may show its own prompt, so call this only when the user asks for it, and away
/// from the UI thread.
pub fn request(permission: Permission) {
    match permission {
        Permission::ScreenRecording => {
            CGRequestScreenCaptureAccess();
        }
        Permission::Accessibility => {
            // SAFETY: the key is a constant, and its value is a boolean as documented.
            unsafe {
                let options = CFDictionary::from_slices(
                    &[kAXTrustedCheckOptionPrompt],
                    &[CFBoolean::new(true)],
                );
                AXIsProcessTrustedWithOptions(Some(options.as_opaque()));
            }
        }
        Permission::InputMonitoring => {
            CGRequestListenEventAccess();
        }
    }
}
