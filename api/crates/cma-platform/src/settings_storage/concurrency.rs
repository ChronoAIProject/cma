//! Observe the latest retained settings revision for concurrency consumers.

use tokio::sync::watch;

use crate::platform::ConcurrencySettings;
use crate::platform_service::StoredPlatformSettings;
use crate::rules::settings_concurrency_notice;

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

    // Open proof — Bind the structured settings comparison and Tokio watch update to the revision rule.
    pub fn observe(&self, stored: &StoredPlatformSettings) {
        self.concurrency.send_if_modified(|snapshot| {
            let Some(notify) = settings_concurrency_notice(
                snapshot.0,
                stored.revision,
                snapshot.1 != stored.settings.concurrency,
            ) else {
                return false;
            };
            *snapshot = (stored.revision, stored.settings.concurrency);
            notify
        });
    }
}
