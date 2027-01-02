//! Stored runtime canary grants in the owner's admission record.

use cma_kit_mongo::transactions::is_duplicate_key;
use mongodb::{
    bson::{self, doc, Bson, DateTime, Document},
    error::{ErrorKind, WriteFailure},
    ClientSession, Collection,
};
use serde::{Deserialize, Serialize};

use crate::canary_grant::{
    canary_expiry_fence, canary_policy_write, CanaryExpiryFence, CanaryGrantState,
    CanaryPolicyWrite,
};
use crate::canary_policy_fields::{canary_policy_authorizes, CanaryPolicyObservation, OWNER_SLOTS};
pub use crate::canary_policy_fields::{CanaryLane, CanaryPolicyAuthority, CanaryPolicyKind};
use crate::claim_cleanup_policy::pool_write_matched;
use crate::pools_store::pool_bson_fields::{bson_field_has_type, bson_field_is_integer, read_i64};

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

#[derive(Debug, thiserror::Error)]
pub enum CanaryPolicyStoreError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("the runtime canary policy does not match current authority")]
    Refused,
    #[error("fresh runtime canary admission is closed")]
    Closed,
}

/// Fence the exact open policy used for the owner's outstanding mutation.
// formal: blocked — Increment the fence of the exact open policy in the caller's transaction. | MongoDB session and BSON | Decode the actual scalar policy and require canary_policy_authorizes before the guarded update in the same session. | canary_policy_fences_only_exact_scalar_authority
pub async fn fence_canary_policy(
    settings: &Collection<Document>,
    authority: &CanaryPolicyAuthority<'_>,
    session: &mut ClientSession,
) -> Result<(), CanaryPolicyStoreError> {
    let Some(row) = settings
        .find_one(doc! { "_id": authority.kind.id() })
        .session(&mut *session)
        .await?
    else {
        return Err(CanaryPolicyStoreError::Closed);
    };
    let stored = CanaryPolicyObservation {
        id: row.get_str("_id").ok(),
        schema_version: read_i64(&row, "document_schema_version").ok(),
        revision: read_i64(&row, "revision").ok(),
        open: row.get_bool("open").ok(),
        catalog_sha256: row.get_str("catalog_sha256").ok(),
        owner_scope_sha256: row.get_str("owner_scope_sha256").ok(),
    };
    if !canary_policy_authorizes(authority, &stored) {
        return Err(CanaryPolicyStoreError::Closed);
    }

    let updated = settings
        .update_one(
            doc! {
                "_id": authority.kind.id(),
                "document_schema_version": authority.schema_version,
                "revision": authority.revision,
                "open": true,
                "catalog_sha256": authority.catalog_sha256,
                "owner_scope_sha256": authority.owner_scope_sha256,
                "$expr": { "$and": [
                    bson_field_is_integer("$document_schema_version"),
                    bson_field_is_integer("$revision"),
                    bson_field_has_type("$open", "bool"),
                    bson_field_has_type("$catalog_sha256", "string"),
                    bson_field_has_type("$owner_scope_sha256", "string"),
                ] },
            },
            doc! { "$inc": { "fence": 1_i64 } },
        )
        .session(session)
        .await?;
    if pool_write_matched(updated.matched_count) {
        Ok(())
    } else {
        Err(CanaryPolicyStoreError::Closed)
    }
}

/// Create or replace the named policy through the caller's majority Settings handle.
// formal: blocked — Apply the chosen initial or successor revision to the stable policy record. | MongoDB collection and BSON | canary_policy_write authorizes the write. A duplicate single-write key or unmatched update is Refused; other driver errors propagate. | canary_policy_configuration_and_fence_preserve_the_named_record
pub async fn configure_canary_policy(
    settings: &Collection<Document>,
    authority: &CanaryPolicyAuthority<'_>,
    open: bool,
) -> Result<i64, CanaryPolicyStoreError> {
    let revision = match canary_policy_write(
        authority.revision,
        authority.catalog_sha256,
        authority.owner_scope_sha256,
    ) {
        CanaryPolicyWrite::Initial => {
            let policy = doc! {
                "_id": authority.kind.id(),
                "document_schema_version": authority.schema_version,
                "revision": 1_i64,
                "open": open,
                "catalog_sha256": authority.catalog_sha256,
                "owner_scope_sha256": authority.owner_scope_sha256,
                "fence": 0_i64,
            };
            return match settings.insert_one(policy).await {
                Ok(_) => Ok(1),
                Err(error)
                    if matches!(
                        error.kind.as_ref(),
                        ErrorKind::Write(WriteFailure::WriteError(_))
                    ) && is_duplicate_key(&error) =>
                {
                    Err(CanaryPolicyStoreError::Refused)
                }
                Err(error) => Err(error.into()),
            };
        }
        CanaryPolicyWrite::Advance(revision) => revision,
        CanaryPolicyWrite::Refused => return Err(CanaryPolicyStoreError::Refused),
    };
    let updated = settings
        .update_one(
            doc! {
                "_id": authority.kind.id(),
                "document_schema_version": authority.schema_version,
                "revision": authority.revision,
                "$expr": { "$and": [
                    bson_field_is_integer("$document_schema_version"),
                    bson_field_is_integer("$revision"),
                ] },
            },
            doc! { "$set": {
                "revision": revision,
                "open": open,
                "catalog_sha256": authority.catalog_sha256,
                "owner_scope_sha256": authority.owner_scope_sha256,
            } },
        )
        .await?;
    if pool_write_matched(updated.matched_count) {
        Ok(revision)
    } else {
        Err(CanaryPolicyStoreError::Refused)
    }
}
