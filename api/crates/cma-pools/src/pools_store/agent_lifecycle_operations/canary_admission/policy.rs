//! Stored runtime canary grants in the owner's admission record.

use mongodb::{
    bson::{self, doc, Bson, DateTime, Document},
    ClientSession, Collection,
};
use serde::{Deserialize, Serialize};

use crate::canary_grant::{canary_expiry_fence, CanaryExpiryFence, CanaryGrantState};
use crate::claim_cleanup_policy::pool_write_matched;

const OWNER_SLOTS: &str = "runtime_canary_slots";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanaryLane {
    Agent,
    DebianDesktop,
}

impl CanaryLane {
    // formal: no decision — Project each lane tag to its distinct persisted field name.
    fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::DebianDesktop => "debian_desktop",
        }
    }

    /// The dotted field used by both readers and updates of the admission record.
    // formal: no decision — Prefix the lane's stored field name with the fixed namespace.
    pub fn path(self) -> String {
        format!("{OWNER_SLOTS}.{}", self.name())
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CanaryGrantSlot {
    pub id: String,
    pub revision: i64,
    pub release_key: String,
    pub manifest_digest: String,
    pub descriptor_sha256: String,
    pub consent_sha256: String,
    pub expires_at: DateTime,
    pub policy_revision: i64,
    pub state: CanaryGrantState,
}

#[derive(Debug, thiserror::Error)]
pub enum CanarySlotReadError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid stored runtime canary grant")]
    Invalid,
}

/// Read one lane of the exact owner using the caller's current snapshot.
// formal: blocked — Read the named owner and lane, then decode its optional grant. | MongoDB session, BSON namespace and Serde | An absent record, namespace or lane returns None. A non-document namespace or invalid selected grant is Invalid. The driver error comes first. | canary_grant_slot_read_uses_the_caller_session_and_exact_lane
pub async fn read_canary_grant_slot(
    admissions: &Collection<Document>,
    owner: &str,
    lane: CanaryLane,
    session: &mut ClientSession,
) -> Result<Option<CanaryGrantSlot>, CanarySlotReadError> {
    let row = admissions
        .find_one(doc! { "_id": owner })
        .projection(doc! { (lane.path()): 1 })
        .session(session)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let Some(slots) = row.get(OWNER_SLOTS) else {
        return Ok(None);
    };
    let Bson::Document(slots) = slots else {
        return Err(CanarySlotReadError::Invalid);
    };
    slots
        .get(lane.name())
        .map(|value| {
            bson::deserialize_from_bson(value.clone()).map_err(|_| CanarySlotReadError::Invalid)
        })
        .transpose()
}

#[derive(Debug, thiserror::Error)]
pub enum CanarySlotWriteError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid runtime canary grant")]
    Invalid,
    #[error("the runtime canary grant or request does not match current authority")]
    Refused,
}

/// Replace the expected slot in the caller's transaction, using MongoDB's own clock.
// formal: blocked — Compare the exact previous owner slot and publish its replacement. | MongoDB session, BSON and server clock | canary_expiry_fence selects the live or elapsed deadlines, and pool_write_matched requires exactly one matching row. | canary_grant_slot_write_fences_authority_and_database_time
pub async fn replace_canary_grant_slot(
    admissions: &Collection<Document>,
    owner: &str,
    lane: CanaryLane,
    expected: Option<&CanaryGrantSlot>,
    next: &CanaryGrantSlot,
    session: &mut ClientSession,
) -> Result<(), CanarySlotWriteError> {
    let key = lane.path();
    let mut filter = doc! { "_id": owner };
    if let Some(expected) = expected {
        filter.insert(format!("{key}.id"), &expected.id);
        filter.insert(format!("{key}.revision"), expected.revision);
    } else {
        filter.insert(&key, doc! { "$exists": false });
    }
    let current_expiry = || format!("${key}.expires_at");
    match canary_expiry_fence(expected.map(|grant| &grant.state), &next.state) {
        CanaryExpiryFence::NewLive => {
            filter.insert("$expr", doc! { "$gt": [next.expires_at, "$$NOW"] });
        }
        CanaryExpiryFence::NewLiveAndPreviousElapsed => {
            filter.insert(
                "$expr",
                doc! { "$and": [
                    doc! { "$gt": [next.expires_at, "$$NOW"] },
                    doc! { "$lte": [current_expiry(), "$$NOW"] },
                ] },
            );
        }
        CanaryExpiryFence::PreviousLive => {
            filter.insert("$expr", doc! { "$gt": [current_expiry(), "$$NOW"] });
        }
        CanaryExpiryFence::Unconditional => {}
    }
    let value = bson::serialize_to_bson(next).map_err(|_| CanarySlotWriteError::Invalid)?;
    let updated = admissions
        .update_one(filter, doc! { "$set": {key: value} })
        .session(session)
        .await?;
    if pool_write_matched(updated.matched_count) {
        Ok(())
    } else {
        Err(CanarySlotWriteError::Refused)
    }
}
