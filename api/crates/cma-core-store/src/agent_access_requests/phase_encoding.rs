//! BSON and JSON spellings for the persisted Agent access phases.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::AgentAccessPhase;

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "AgentAccessPhase",
    rename = "AgentAccessPhase",
    rename_all = "snake_case"
)]
enum PhaseEncoding {
    Pending,
    Connecting,
    WaitingQuiet,
    Updating,
    Pausing,
    Granting,
    Reviving,
    Notifying,
    Succeeded,
    Denied,
    Failed,
}

impl Serialize for AgentAccessPhase {
    // formal: blocked — Encode the stored phase spelling. | serde | Serde emits the enum name and tag from PhaseEncoding. | agent_access_requests::access_request_phases_keep_their_stored_tags_and_public_status
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PhaseEncoding::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for AgentAccessPhase {
    // formal: blocked — Decode the exact stored phase spelling. | serde | Serde reads the tag and rejects unknown values with its existing diagnostic. | agent_access_requests::access_request_phases_keep_their_stored_tags_and_public_status
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        PhaseEncoding::deserialize(deserializer)
    }
}
