//! Stable identities, written as `step-003` in files and on screen.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

/// The text is not a well-formed ID of the expected kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidId;

impl fmt::Display for InvalidId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a valid ID")
    }
}

impl std::error::Error for InvalidId {}

macro_rules! numbered_id {
    ($(#[$doc:meta])* $name:ident($number:ty), $prefix:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub $number);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($prefix, "-{:03}"), self.0)
            }
        }

        impl FromStr for $name {
            type Err = InvalidId;

            /// Accepts only the exact text `Display` writes, so that one ID never has
            /// two spellings.
            fn from_str(text: &str) -> Result<Self, InvalidId> {
                text.strip_prefix(concat!($prefix, "-"))
                    .and_then(|digits| digits.parse().ok())
                    .map(Self)
                    .filter(|id| id.to_string() == text)
                    .ok_or(InvalidId)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer)?
                    .parse()
                    .map_err(D::Error::custom)
            }
        }
    };
}

numbered_id! {
    /// An authored step. Never reused within a workflow.
    StepId(u32), "step"
}

numbered_id! {
    /// Position of an observed event within its session. Later events compare greater.
    EventId(u64), "event"
}

numbered_id! {
    /// An image or other file captured as evidence.
    AssetId(u64), "asset"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_zero_padded_but_not_truncated() {
        assert_eq!(StepId(3).to_string(), "step-003");
        assert_eq!(StepId(1234).to_string(), "step-1234");
    }

    #[test]
    fn only_the_canonical_spelling_is_accepted() {
        assert_eq!("event-012".parse(), Ok(EventId(12)));
        for text in [
            "event-12",
            "event-0012",
            "event-+12",
            "step-012",
            "event-",
            "",
        ] {
            assert_eq!(text.parse::<EventId>(), Err(InvalidId), "{text:?}");
        }
    }
}
