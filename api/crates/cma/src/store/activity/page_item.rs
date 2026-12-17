use layer2_core::{ActivityRecord, ActivitySummary};
use serde::de::DeserializeOwned;

pub(super) trait ActivityPageItem: DeserializeOwned + Send + Sync + Unpin {
    fn set_recorded_at(&mut self, recorded_at: String);
}

impl ActivityPageItem for ActivityRecord {
    fn set_recorded_at(&mut self, recorded_at: String) {
        self.recorded_at = Some(recorded_at);
    }
}

impl ActivityPageItem for ActivitySummary {
    fn set_recorded_at(&mut self, recorded_at: String) {
        self.recorded_at = Some(recorded_at);
    }
}
