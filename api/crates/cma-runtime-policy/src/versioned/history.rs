use serde::{Deserialize, Serialize};

/// Historical audit facts. A reset keeps its recorded effective value even when
/// a later profile assigns a different default to the same key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedSwitchDecision {
    pub override_value: Option<bool>,
    pub effective: bool,
}

impl RecordedSwitchDecision {
    pub fn agrees_with_override(self) -> bool {
        self.override_value
            .is_none_or(|explicit| explicit == self.effective)
    }
}
