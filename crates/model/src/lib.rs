//! Workflow model: the versioned, human-reviewed document that storage
//! persists and the exporter publishes.
#![forbid(unsafe_code)]

use std::fmt;

/// Version of a stored or exported document format.
///
/// A major change breaks existing readers; a minor change only adds to the format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchemaVersion {
    pub major: u32,
    pub minor: u32,
}

impl SchemaVersion {
    pub const fn new(major: u32, minor: u32) -> Self {
        Self { major, minor }
    }

    /// Whether software supporting `self` may modify a document at `document`.
    ///
    /// Any newer document is refused, including a newer minor version: rewriting
    /// it could drop fields this version does not know about.
    pub fn can_modify(self, document: SchemaVersion) -> bool {
        document.major == self.major && document.minor <= self.minor
    }
}

impl fmt::Display for SchemaVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_documents_are_not_modifiable() {
        let supported = SchemaVersion::new(1, 2);
        assert!(supported.can_modify(SchemaVersion::new(1, 0)));
        assert!(supported.can_modify(SchemaVersion::new(1, 2)));
        assert!(!supported.can_modify(SchemaVersion::new(1, 3)));
        assert!(!supported.can_modify(SchemaVersion::new(2, 0)));
    }

    #[test]
    fn displays_as_major_dot_minor() {
        assert_eq!(SchemaVersion::new(1, 0).to_string(), "1.0");
    }
}
