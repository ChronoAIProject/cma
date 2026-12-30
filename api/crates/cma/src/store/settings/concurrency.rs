//! Observe the latest retained settings revision for concurrency consumers.

use tokio::sync::watch;

use super::{ConcurrencySettings, StoredPlatformSettings};

pub struct SettingsConcurrency {
    concurrency: watch::Sender<(u64, ConcurrencySettings)>,
}

impl Default for SettingsConcurrency {
    fn default() -> Self {
        Self {
            concurrency: watch::Sender::new((0, ConcurrencySettings::default())),
        }
    }
}

impl SettingsConcurrency {
    pub fn subscribe(&self) -> watch::Receiver<(u64, ConcurrencySettings)> {
        self.concurrency.subscribe()
    }

    pub fn observe(&self, stored: &StoredPlatformSettings) {
        self.concurrency.send_if_modified(|snapshot| {
            if stored.revision <= snapshot.0 {
                return false;
            }
            let changed = snapshot.1 != stored.settings.concurrency;
            *snapshot = (stored.revision, stored.settings.concurrency);
            changed
        });
    }
}
