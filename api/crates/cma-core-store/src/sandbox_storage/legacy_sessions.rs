//! Legacy Sandbox desktop session records and the parent activity fence.

use cma_kit_mongo::transactions::is_duplicate_key;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{seconds_from_rfc3339, SandboxId};
use mongodb::bson::{doc, Document};
use mongodb::{options::IndexOptions, IndexModel};

use super::desktop_lease_evidence::{EXPIRY_INDEX, LEGACY_V1_FIELD_COUNT, MAX_SESSION_ID_BYTES};
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

impl CoreStore {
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
        if changed.matched_count != 1 {
            return Err(SandboxStoreError::NotFound);
        }
        self.fence_active_sandbox(sandbox_id, work_query).await
    }

    pub async fn close_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
        work_query: fn(Document) -> Document,
    ) -> Result<(), SandboxStoreError> {
        if sandbox_id.as_str().trim().is_empty()
            || session_id.trim().is_empty()
            || session_id.len() > MAX_SESSION_ID_BYTES
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "sandbox session request is invalid",
            ));
        }
        let removed = self
            .sandbox_sessions()
            .delete_one(doc! { "_id": session_id, "sandbox_id": sandbox_id.as_str() })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        if removed.deleted_count == 1 {
            self.fence_active_sandbox(sandbox_id, work_query).await?;
        }
        Ok(())
    }

    pub async fn has_open_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        observed_at: &str,
    ) -> Result<bool, SandboxStoreError> {
        if sandbox_id.as_str().trim().is_empty() || seconds_from_rfc3339(observed_at).is_none() {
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
        if changed.matched_count == 1 {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    }
}

/// Only the exact unversioned shape written by #1341 is a known v1 lease.
pub fn is_legacy_v1(document: &Document) -> bool {
    if document.len() != LEGACY_V1_FIELD_COUNT {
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

fn validate(
    sandbox_id: &SandboxId,
    session_id: &str,
    lease_expires_at: &str,
) -> Result<(), SandboxStoreError> {
    if sandbox_id.as_str().trim().is_empty()
        || session_id.trim().is_empty()
        || session_id.len() > MAX_SESSION_ID_BYTES
        || seconds_from_rfc3339(lease_expires_at).is_none()
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "sandbox session request is invalid",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
