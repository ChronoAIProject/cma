//! Legacy Sandbox desktop session records and the parent activity fence.

use cma_kit_mongo::transactions::is_duplicate_key;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{seconds_from_rfc3339, SandboxId};
use mongodb::bson::{doc, Document};
use mongodb::{options::IndexOptions, IndexModel};

use super::desktop_lease_evidence::EXPIRY_INDEX;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;

use rules::{
    legacy_field_count, legacy_refusal_answer, legacy_session_write, valid_legacy_target,
    valid_legacy_timed_target, LegacyRefusalAnswers, LegacySessionTarget, LegacySessionWrite,
    LegacyWriteRefusal,
};

impl CoreStore {
    // formal: core — Validate the lease, fence the parent and preserve the insert error. | MongoDB and RFC 3339 | Map a duplicate key to Conflict and retain the original text for other errors. | sandbox_storage::legacy_sessions::rules::legacy_target_and_time
    pub async fn open_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
        work_query: fn(Document) -> Document,
    ) -> Result<(), SandboxStoreError> {
        validate(sandbox_id, session_id, lease_expires_at)?;
        self.fence_active_sandbox(sandbox_id, work_query).await?;
        self.sandbox_sessions()
            .insert_one(doc! {
                "_id": session_id,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "sandbox_id": sandbox_id.as_str(),
                "lease_expires_at": lease_expires_at,
            })
            .await
            .map(|_| ())
            .map_err(|error| {
                if is_duplicate_key(&error) {
                    SandboxStoreError::Conflict
                } else {
                    SandboxStoreError::Unavailable(error.to_string())
                }
            })
    }

    // formal: core — Renew the exact retained lease before fencing its parent. | MongoDB and RFC 3339 | Preserve target validation and require one matched renewal. | sandbox_storage::legacy_sessions::rules::legacy_session_write
    pub async fn renew_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
        work_query: fn(Document) -> Document,
    ) -> Result<(), SandboxStoreError> {
        validate(sandbox_id, session_id, lease_expires_at)?;
        let changed = self
            .sandbox_sessions()
            .update_one(
                doc! {
                    "_id": session_id, "sandbox_id": sandbox_id.as_str(),
                    "$or": [
                        { "document_schema_version": {
                            "$eq": DOCUMENT_SCHEMA_VERSION, "$type": ["int", "long"],
                            "$not": { "$type": "array" },
                        } },
                        { "document_schema_version": { "$exists": false } },
                    ],
                },
                doc! { "$set": {
                    "lease_expires_at": lease_expires_at,
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                } },
            )
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        legacy_session_write(LegacySessionWrite::Renew, changed.matched_count)
            .map_err(write_refusal)?;
        self.fence_active_sandbox(sandbox_id, work_query).await
    }

    // formal: core — Close the exact lease and fence its parent on a single deletion. | MongoDB | Require the original target and preserve the delete acknowledgement check. | sandbox_storage::legacy_sessions::rules::legacy_session_write
    pub async fn close_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
        work_query: fn(Document) -> Document,
    ) -> Result<(), SandboxStoreError> {
        if !valid_legacy_target(LegacySessionTarget::Lease {
            sandbox: sandbox_id.as_str(),
            session: session_id,
        }) {
            return Err(SandboxStoreError::InvalidTransaction(
                "sandbox session request is invalid",
            ));
        }
        let removed = self
            .sandbox_sessions()
            .delete_one(doc! { "_id": session_id, "sandbox_id": sandbox_id.as_str() })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        if legacy_session_write(LegacySessionWrite::Close, removed.deleted_count)
            .map_err(write_refusal)?
        {
            self.fence_active_sandbox(sandbox_id, work_query).await?;
        }
        Ok(())
    }

    // formal: core — Qualify the exact observation before reading any live lease. | MongoDB and RFC 3339 | Use the original timestamp and requested Sandbox ID. | sandbox_storage::legacy_sessions::rules::legacy_target_and_time
    pub async fn has_open_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        observed_at: &str,
    ) -> Result<bool, SandboxStoreError> {
        if !valid_legacy_timed_target(LegacySessionTarget::Sandbox(sandbox_id.as_str()), || {
            seconds_from_rfc3339(observed_at)
        }) {
            return Err(SandboxStoreError::InvalidTransaction(
                "sandbox session observation is invalid",
            ));
        }
        self.sandbox_sessions()
            .find_one(doc! {
                "sandbox_id": sandbox_id.as_str(),
                "lease_expires_at": { "$gt": observed_at },
            })
            .await
            .map(|row| row.is_some())
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
    }

    // formal: core — Fence an Active Sandbox only on one acknowledged match. | MongoDB | Apply the exact acknowledgement rule. | sandbox_storage::legacy_sessions::rules::legacy_session_write
    async fn fence_active_sandbox(
        &self,
        sandbox_id: &SandboxId,
        work_query: fn(Document) -> Document,
    ) -> Result<(), SandboxStoreError> {
        let changed = self
            .sandboxes()
            .update_one(
                work_query(doc! {
                    "_id": sandbox_id.as_str(),
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "status": "active",
                }),
                doc! { "$inc": { "desktop_activity_fence": 1_i64 } },
            )
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        legacy_session_write(LegacySessionWrite::ParentFence, changed.matched_count)
            .map(|_| ())
            .map_err(write_refusal)
    }
}

/// Only the exact unversioned shape written by #1341 is a known v1 lease.
// formal: core — Require the exact unversioned field count, then validate the observed legacy lease. | BSON Document | Decode the three original string fields and use their original validator. | sandbox_storage::legacy_sessions::rules::legacy_field_count
pub fn is_legacy_v1(document: &Document) -> bool {
    if !legacy_field_count(document.len()) {
        return false;
    }
    let (Ok(id), Ok(sandbox_id), Ok(expiry)) = (
        document.get_str("_id"),
        document.get_str("sandbox_id"),
        document.get_str("lease_expires_at"),
    ) else {
        return false;
    };
    validate(&SandboxId(sandbox_id.to_owned()), id, expiry).is_ok()
}

// formal: no decision — Encode the fixed legacy expiry index definition.
pub fn expiry_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! { "sandbox_id": 1, "lease_expires_at": 1 })
        .options(
            IndexOptions::builder()
                .name(EXPIRY_INDEX.to_owned())
                .build(),
        )
        .build()
}

// formal: core — Require the original bounded lease identity and a decoded timestamp. | RFC 3339 | Preserve the original request error and decode only after identity validation. | sandbox_storage::legacy_sessions::rules::legacy_target_and_time
fn validate(
    sandbox_id: &SandboxId,
    session_id: &str,
    lease_expires_at: &str,
) -> Result<(), SandboxStoreError> {
    if !valid_legacy_timed_target(
        LegacySessionTarget::Lease {
            sandbox: sandbox_id.as_str(),
            session: session_id,
        },
        || seconds_from_rfc3339(lease_expires_at),
    ) {
        return Err(SandboxStoreError::InvalidTransaction(
            "sandbox session request is invalid",
        ));
    }
    Ok(())
}

#[doc(hidden)]
// formal: blocked — Hand the two public errors to legacy_refusal_answer, which chooses between them. | Layer 2 store error | A missing session is NotFound and a changed parent is Conflict. | sandbox_storage::legacy_sessions::tests::each_refused_write_keeps_its_public_error
pub fn write_refusal(refusal: LegacyWriteRefusal) -> SandboxStoreError {
    legacy_refusal_answer(
        refusal,
        LegacyRefusalAnswers {
            not_found: SandboxStoreError::NotFound,
            conflict: SandboxStoreError::Conflict,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rules::MAX_SESSION_ID_BYTES;

    #[test]
    fn each_refused_write_keeps_its_public_error() {
        assert_eq!(
            write_refusal(LegacyWriteRefusal::MissingSession),
            SandboxStoreError::NotFound
        );
        assert_eq!(
            write_refusal(LegacyWriteRefusal::ParentConflict),
            SandboxStoreError::Conflict
        );
    }

    #[test]
    fn legacy_shape_requires_exact_fields_and_original_writer_validation() {
        let row = doc! {
            "_id": "desktop-lease",
            "sandbox_id": "sbx_legacy",
            "lease_expires_at": "2026-11-06T00:01:30Z",
        };
        assert!(is_legacy_v1(&row));
        for (key, value) in [
            ("_id", " ".into()),
            ("_id", "x".repeat(MAX_SESSION_ID_BYTES + 1)),
            ("sandbox_id", " ".into()),
            ("lease_expires_at", "invalid".into()),
        ] {
            let mut invalid = row.clone();
            invalid.insert(key, value);
            assert!(!is_legacy_v1(&invalid));
        }
        for key in ["document_schema_version", "unknown_field"] {
            let mut invalid = row.clone();
            invalid.insert(key, 1_i64);
            assert!(!is_legacy_v1(&invalid));
        }
    }
}
