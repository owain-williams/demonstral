//! The user's list of apps that must never be recorded.

use std::{io, path::PathBuf};

use demonstral_policy::{BlockedApp, BlockedApps};

use crate::{
    document,
    error::{Result, While},
    files,
};

const FILE: &str = "blocked-apps.json";
const VERSION: u32 = 1;

/// Keeps the list in one directory. Every method reads or writes files, so call it away
/// from the UI thread, one at a time.
#[derive(Clone, Debug)]
pub struct BlockedAppsStore {
    dir: PathBuf,
}

impl BlockedAppsStore {
    /// Nothing is created until the first app is blocked.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Reads the list, which is empty if nothing was ever blocked. After an error it is
    /// unknown what the user blocked, so no window may be selected.
    pub fn load(&self) -> Result<BlockedApps> {
        match self.dir.join(FILE).symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BlockedApps::default()),
            _ => document::read(&self.dir, FILE, VERSION),
        }
    }

    /// Blocks an app and returns the saved list.
    pub fn block(&self, app: BlockedApp) -> Result<BlockedApps> {
        self.change(|apps| apps.block(app))
    }

    /// Removes an app from the user's list and returns the saved list.
    pub fn unblock(&self, bundle_id: &str) -> Result<BlockedApps> {
        self.change(|apps| apps.unblock(bundle_id))
    }

    fn change(&self, change: impl FnOnce(&mut BlockedApps)) -> Result<BlockedApps> {
        // Refuses to replace a damaged or newer list.
        let mut apps = self.load()?;
        change(&mut apps);
        files::create_private_dir(&self.dir)
            .and_then(|()| document::write(&self.dir, FILE, VERSION, &apps))
            .doing("save the blocked apps")?;
        Ok(apps)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::Error;

    fn notes() -> BlockedApp {
        BlockedApp {
            bundle_id: "com.apple.Notes".into(),
            name: "Notes".into(),
        }
    }

    #[test]
    fn a_blocked_app_stays_blocked_until_it_is_removed() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("Demonstral");
        let store = || BlockedAppsStore::new(&dir);
        assert_eq!(store().load().unwrap(), BlockedApps::default());
        assert!(!dir.exists(), "reading creates nothing");

        store().block(notes()).unwrap();
        assert_eq!(store().load().unwrap().apps(), [notes()]);
        store().unblock("com.apple.Notes").unwrap();
        assert!(store().load().unwrap().apps().is_empty());
    }

    #[test]
    fn an_unreadable_list_is_an_error_and_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let store = BlockedAppsStore::new(dir.path());
        let file = dir.path().join(FILE);
        for (content, newer) in [("{", false), (r#"{"schemaVersion": 2}"#, true)] {
            fs::write(&file, content).unwrap();
            for result in [store.load(), store.block(notes())] {
                let error = result.unwrap_err();
                assert_eq!(matches!(error, Error::NewerVersion { .. }), newer);
            }
            assert_eq!(fs::read_to_string(&file).unwrap(), content);
        }
    }
}
