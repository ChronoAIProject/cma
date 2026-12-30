//! Observe the latest retained settings revision for concurrency consumers.

use tokio::sync::watch;

use crate::platform::ConcurrencySettings;
use crate::platform_service::StoredPlatformSettings;
use crate::rules::observe_settings_concurrency;

/// Publish the newest settings revision to the local admission consumers.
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

    // formal: core — Apply the retained settings update under the Tokio watch lock and return its notification flag. | rules::observe_settings_concurrency
    pub fn observe(&self, stored: &StoredPlatformSettings) {
        self.concurrency.send_if_modified(|snapshot| {
            observe_settings_concurrency(snapshot, stored.revision, stored.settings.concurrency)
        });
    }
}
