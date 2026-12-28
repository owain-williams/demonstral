//! Which apps can never be recorded.

use serde::{Deserialize, Serialize};

/// Demonstral's own bundle ID, as in `packaging/Info.plist`.
const DEMONSTRAL: &str = "io.github.owain-williams.demonstral";

/// An app as macOS describes it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct App {
    /// Absent for a program that is not a normal app bundle.
    pub bundle_id: Option<String>,
    pub name: String,
}

/// Why an app's windows cannot be selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exclusion {
    /// Demonstral itself.
    Demonstral,
    /// A built-in exclusion, which cannot be removed.
    BuiltIn,
    BlockedByUser,
    /// The app has no bundle ID, so it cannot be checked against the exclusions.
    Unidentified,
}

/// An exclusion that is part of Demonstral. There is deliberately no way to change these.
pub struct BuiltIn {
    pub name: &'static str,
    /// Each matches this bundle ID and every ID below it, so that helpers and other
    /// editions are covered: `com.bitwarden` matches `com.bitwarden.desktop`.
    bundle_ids: &'static [&'static str],
}

pub const BUILT_IN: [BuiltIn; 8] = [
    BuiltIn {
        name: "Passwords",
        bundle_ids: &["com.apple.Passwords"],
    },
    BuiltIn {
        name: "Keychain Access",
        bundle_ids: &["com.apple.keychainaccess"],
    },
    BuiltIn {
        name: "1Password",
        bundle_ids: &["com.1password", "com.agilebits"],
    },
    BuiltIn {
        name: "Bitwarden",
        bundle_ids: &["com.bitwarden"],
    },
    BuiltIn {
        name: "LastPass",
        bundle_ids: &["com.lastpass"],
    },
    BuiltIn {
        name: "Dashlane",
        bundle_ids: &["com.dashlane"],
    },
    BuiltIn {
        name: "KeePassXC",
        bundle_ids: &["org.keepassxc"],
    },
    BuiltIn {
        name: "macOS security prompts",
        bundle_ids: &[
            "com.apple.SecurityAgent",
            "com.apple.LocalAuthentication",
            "com.apple.loginwindow",
        ],
    },
];

impl BuiltIn {
    fn matches(&self, app: &App) -> bool {
        // The name is checked too, in case an edition has an ID we do not know.
        begins_with(&app.name, self.name, |next| !next.is_alphanumeric())
            || app.bundle_id.as_deref().is_some_and(|id| {
                self.bundle_ids
                    .iter()
                    .any(|excluded| begins_with(id, excluded, |next| next == '.'))
            })
    }
}

/// Whether `text` is `prefix`, or continues it with a character that `ends_prefix`
/// accepts. Ignores ASCII case, as macOS does for bundle IDs.
fn begins_with(text: &str, prefix: &str, ends_prefix: impl Fn(char) -> bool) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        && text[prefix.len()..].chars().next().is_none_or(ends_prefix)
}

/// An app the user chose never to record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedApp {
    pub bundle_id: String,
    /// What the app was called when it was blocked, for display only.
    pub name: String,
}

/// The apps the user blocked. The built-in exclusions always apply as well, and are not
/// in this list, so nothing done to it can remove one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedApps {
    apps: Vec<BlockedApp>,
}

impl BlockedApps {
    pub fn apps(&self) -> &[BlockedApp] {
        &self.apps
    }

    /// Blocks an app, once.
    pub fn block(&mut self, app: BlockedApp) {
        if !self.contains(&app.bundle_id) {
            self.apps.push(app);
            self.apps.sort_by_key(|app| app.name.to_lowercase());
        }
    }

    pub fn unblock(&mut self, bundle_id: &str) {
        self.apps
            .retain(|app| !app.bundle_id.eq_ignore_ascii_case(bundle_id));
    }

    fn contains(&self, bundle_id: &str) -> bool {
        self.apps
            .iter()
            .any(|app| app.bundle_id.eq_ignore_ascii_case(bundle_id))
    }

    /// Why this app cannot be recorded, or `None` if its windows may be selected.
    pub fn exclusion(&self, app: &App) -> Option<Exclusion> {
        if BUILT_IN.iter().any(|built_in| built_in.matches(app)) {
            return Some(Exclusion::BuiltIn);
        }
        let Some(id) = app.bundle_id.as_deref().filter(|id| !id.is_empty()) else {
            return Some(Exclusion::Unidentified);
        };
        if id.eq_ignore_ascii_case(DEMONSTRAL) {
            Some(Exclusion::Demonstral)
        } else if self.contains(id) {
            Some(Exclusion::BlockedByUser)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(bundle_id: &str, name: &str) -> App {
        App {
            bundle_id: Some(bundle_id.into()),
            name: name.into(),
        }
    }

    #[test]
    fn password_managers_are_excluded_by_id_or_name() {
        let none = BlockedApps::default();
        for (id, name) in [
            ("com.apple.Passwords", "Wachtwoorden"),
            ("com.apple.keychainaccess", "Sleutelhangertoegang"),
            ("com.1password.1password", "1Password"),
            ("com.agilebits.onepassword7", "1Password 7"),
            ("com.bitwarden.desktop", "Bitwarden"),
            ("com.lastpass.lastpassmacdesktop", "LastPass"),
            ("COM.LastPass.LastPass", "Vault"),
            ("com.dashlane.Dashlane", "Dashlane"),
            ("org.keepassxc.keepassxc", "KeePassXC"),
            ("com.apple.SecurityAgent", "SecurityAgent"),
            // Unknown IDs, recognised by name.
            ("example.unknown", "Dashlane"),
            ("example.unknown", "bitwarden – Nightly"),
        ] {
            assert_eq!(
                none.exclusion(&app(id, name)),
                Some(Exclusion::BuiltIn),
                "{id} {name}"
            );
        }
    }

    #[test]
    fn other_apps_are_allowed() {
        let none = BlockedApps::default();
        for (id, name) in [
            ("com.apple.Safari", "Safari"),
            ("com.bitwardenish.app", "Bitwardenish"),
            ("io.github.owain-williams.demonstral.fixture", "Fixture"),
            ("example.accents", "Pässwörds"),
        ] {
            assert_eq!(none.exclusion(&app(id, name)), None, "{id}");
        }
    }

    #[test]
    fn built_in_exclusions_survive_changes_to_the_users_list() {
        let mut blocked = BlockedApps::default();
        blocked.block(BlockedApp {
            bundle_id: "com.bitwarden.desktop".into(),
            name: "Bitwarden".into(),
        });
        blocked.unblock("com.bitwarden.desktop");
        assert!(blocked.apps().is_empty());
        assert_eq!(
            blocked.exclusion(&app("com.bitwarden.desktop", "Bitwarden")),
            Some(Exclusion::BuiltIn)
        );
    }

    #[test]
    fn a_user_can_block_and_unblock_an_app() {
        let notes = app("com.apple.Notes", "Notes");
        let entry = BlockedApp {
            bundle_id: "com.apple.Notes".into(),
            name: "Notes".into(),
        };
        let mut blocked = BlockedApps::default();
        blocked.block(entry.clone());
        blocked.block(entry);
        assert_eq!(blocked.apps().len(), 1);
        assert_eq!(blocked.exclusion(&notes), Some(Exclusion::BlockedByUser));
        blocked.unblock("com.apple.notes");
        assert_eq!(blocked.exclusion(&notes), None);
    }

    #[test]
    fn demonstral_and_apps_that_cannot_be_identified_are_excluded() {
        let none = BlockedApps::default();
        assert!(include_str!("../../../packaging/Info.plist").contains(DEMONSTRAL));
        assert_eq!(
            none.exclusion(&app(DEMONSTRAL, "Demonstral")),
            Some(Exclusion::Demonstral)
        );
        for bundle_id in [None, Some(String::new())] {
            let tool = App {
                bundle_id,
                name: "tool".into(),
            };
            assert_eq!(none.exclusion(&tool), Some(Exclusion::Unidentified));
        }
    }
}
