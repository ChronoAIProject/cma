//! Session-taking desktop authority updates and exact-authority release.

use std::time::{Duration, UNIX_EPOCH};

use layer2_core::sandbox::store::{DesktopSessionRequest, SandboxStoreError};
use layer3_adapter::DesktopOwnership;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
    ClientSession,
};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{exclusive_epoch_bson, exclusive_stamp_millis};

pub enum ExclusiveSessionError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl CoreStore {
    pub async fn claim_exclusive_desktop_in(
        &self,
        request: &DesktopSessionRequest,
        previous: Option<&DesktopOwnership>,
        session: &mut ClientSession,
        work_query: fn(Document) -> Document,
    ) -> Result<DesktopOwnership, ExclusiveSessionError> {
        let runtime = mongodb::bson::serialize_to_bson(&request.runtime)
            .map_err(|_| ExclusiveSessionError::Domain(SandboxStoreError::Conflict))?;
        let mut increments = doc! { "desktop_activity_fence": 1_i64 };
        if previous.is_none() {
            increments.insert("desktop_session_epoch", 1_i64);
        }
        let mut filter = doc! {
            "_id": request.sandbox_id.as_str(), "status": "active",
            "document_schema_version": DOCUMENT_SCHEMA_VERSION, "record.runtime": runtime,
        };
        if let Some(previous) = previous {
            // Check the renewal fence in the maintenance-serializing write itself.
            filter.insert("desktop_session_epoch", previous.epoch as i64);
        }
        // Both session admission and maintenance write this document in their
        // snapshot transaction. A phantom session cannot slip between proof and pause.
        let row = self
            .sandboxes()
            .find_one_and_update(work_query(filter), doc! { "$inc": increments })
            .projection(doc! { "desktop_session_epoch": 1, "authority_now": "$$NOW" })
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await
            .map_err(ExclusiveSessionError::Driver)?
            .ok_or(ExclusiveSessionError::Domain(SandboxStoreError::Conflict))?;
        let epoch = row
            .get_i64("desktop_session_epoch")
            .ok()
            .and_then(|value| u64::try_from(value).ok())
            .ok_or(ExclusiveSessionError::Domain(SandboxStoreError::Conflict))?;
        let issued_at_ms = row
            .get_datetime("authority_now")
            .map_err(|_| ExclusiveSessionError::Domain(unavailable()))?
            .timestamp_millis();
        let expires_at_ms = (issued_at_ms / 1000 + 15) * 1000;
        let authority = DesktopOwnership {
            sandbox_id: request.sandbox_id.to_string(),
            session_id: request.session_id.clone(),
            runtime_id: request.runtime.runtime_id.clone(),
            boot_id: request.runtime.boot_id.clone(),
            epoch,
            issued_at_ms,
            expires_at_ms,
        };
        authority
            .validate()
            .map_err(|_| ExclusiveSessionError::Domain(SandboxStoreError::Conflict))?;
        let now = stamp(issued_at_ms);
        let expiry = stamp(expires_at_ms);
        if let Some(previous) = previous {
            let mut filter = exact(previous);
            filter.insert("expires_at_ms", previous.expires_at_ms);
            filter.insert("lease_expires_at", doc! { "$gt": &now });
            let changed = self
                .sandbox_sessions()
                .update_one(
                    filter,
                    doc! { "$set": {
                        "issued_at_ms": issued_at_ms, "expires_at_ms": expires_at_ms,
                        "lease_expires_at": expiry,
                    } },
                )
                .session(&mut *session)
                .await
                .map_err(ExclusiveSessionError::Driver)?;
            if changed.matched_count != 1 {
                return Err(ExclusiveSessionError::Domain(SandboxStoreError::Conflict));
            }
        } else {
            let mut document = exact(&authority);
            document.insert("issued_at_ms", issued_at_ms);
            document.insert("expires_at_ms", expires_at_ms);
            document.insert("lease_expires_at", expiry);
            // The parent fence serializes competing admissions. Combine the normal
            // empty-set check and insert; matching any retained row is a no-op,
            // leaving legacy exclusion and expiry inspection to this same snapshot.
            let inserted = self
                .sandbox_sessions()
                .update_one(
                    doc! { "sandbox_id": &authority.sandbox_id },
                    doc! { "$setOnInsert": &document },
                )
                .upsert(true)
                .session(&mut *session)
                .await
                .map_err(ExclusiveSessionError::Driver)?;
            if inserted.upserted_id.as_ref().and_then(Bson::as_str)
                == Some(authority.session_id.as_str())
            {
                return Ok(authority);
            }
            if inserted.matched_count != 1
                || inserted.modified_count != 0
                || inserted.upserted_id.is_some()
            {
                return Err(ExclusiveSessionError::Domain(unavailable()));
            }
            // Existing evidence is the slow path. The expiry index supplies the
            // latest lease so an older row cannot hide a live legacy session.
            let latest = self
                .sandbox_sessions()
                .find_one(doc! { "sandbox_id": &authority.sandbox_id })
                .sort(doc! { "lease_expires_at": -1 })
                .projection(doc! { "_id": 0, "lease_expires_at": 1 })
                .session(&mut *session)
                .await
                .map_err(ExclusiveSessionError::Driver)?
                .ok_or(ExclusiveSessionError::Domain(unavailable()))?;
            let latest_expiry = latest
                .get_str("lease_expires_at")
                .map_err(|_| ExclusiveSessionError::Domain(unavailable()))?;
            if layer2_core::seconds_from_rfc3339(latest_expiry).is_none() {
                return Err(ExclusiveSessionError::Domain(unavailable()));
            }
            if latest_expiry > now.as_str() {
                return Err(ExclusiveSessionError::Domain(SandboxStoreError::Conflict));
            }
            // The permanent epoch is on the Sandbox. Reclaim expired evidence
            // only when the read proved it exists, without resetting that epoch.
            let reclaimed = self
                .sandbox_sessions()
                .delete_many(doc! {
                    "sandbox_id": &authority.sandbox_id, "lease_expires_at": { "$lte": &now },
                })
                .session(&mut *session)
                .await
                .map_err(ExclusiveSessionError::Driver)?;
            tracing::debug!(
                rows = reclaimed.deleted_count,
                "desktop expired evidence reclaimed"
            );
            self.sandbox_sessions()
                .insert_one(document)
                .session(session)
                .await
                .map_err(ExclusiveSessionError::Driver)?;
        }
        Ok(authority)
    }

    pub async fn release_exclusive_desktop(
        &self,
        authority: &DesktopOwnership,
    ) -> Result<(), SandboxStoreError> {
        authority
            .validate()
            .map_err(|_| SandboxStoreError::Conflict)?;
        self.sandbox_sessions()
            .delete_one(exact(authority))
            .write_concern(mongodb::options::WriteConcern::majority())
            .await
            .map_err(|_| unavailable())?;
        Ok(())
    }
}

// formal: core — Render the original Desktop session authority and its signed BSON epoch. | BSON Document | Encode the supplied authority fields without changing their identity. | rules::exclusive_epoch_bson
pub fn exact(authority: &DesktopOwnership) -> Document {
    doc! {
        "_id": &authority.session_id, "sandbox_id": &authority.sandbox_id,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION, "epoch": exclusive_epoch_bson(authority.epoch),
        "runtime_id": &authority.runtime_id, "boot_id": &authority.boot_id,
    }
}

// formal: core — Clamp the original milliseconds before the existing time formatter. | SystemTime formatting | Use the checked epoch floor. | rules::exclusive_stamp_millis
pub fn stamp(millis: i64) -> String {
    layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_millis(exclusive_stamp_millis(millis)))
}

// formal: no decision — Return the fixed public Desktop storage error.
pub fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("shared desktop session authority unavailable".into())
}
