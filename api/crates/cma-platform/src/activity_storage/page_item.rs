use crate::{ActivityRecord, ActivitySummary};
use serde::de::DeserializeOwned;

pub trait ActivityPageItem: DeserializeOwned + Send + Sync + Unpin {
    fn set_recorded_at(&mut self, recorded_at: String);
}

impl ActivityPageItem for ActivityRecord {
    // formal: no decision — Store the supplied timestamp in the record's recorded-time field.
    fn set_recorded_at(&mut self, recorded_at: String) {
        self.recorded_at = Some(recorded_at);
    }
}

impl ActivityPageItem for ActivitySummary {
    // formal: no decision — Store the supplied timestamp in the summary's recorded-time field.
    fn set_recorded_at(&mut self, recorded_at: String) {
        self.recorded_at = Some(recorded_at);
    }
}
