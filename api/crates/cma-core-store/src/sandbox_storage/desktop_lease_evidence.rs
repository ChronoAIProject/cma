//! Prove desktop leases expired from the same snapshot used for pause admission.
use layer2_core::{
    sandbox::{has_open_desktop_session, InactivityPauseRefusal as Refusal},
    SandboxId,
};
use layer3_adapter::DesktopOwnership;
use mongodb::{
    bson::{doc, Bson, Document},
    options::Hint,
    ClientSession,
};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
pub mod rules;
use rules::{
    desktop_evidence_clock as stamp_ms, desktop_lease_authority, desktop_lease_clear,
    desktop_lease_expiry, desktop_lease_identity, desktop_lease_shape_from_fields,
    desktop_query_readiness, desktop_row_refusal, desktop_scan_row, LeaseShape, ObservedVersion,
};

pub const EXPIRY_INDEX: &str = "sandbox_session_expiry";
pub const LEGACY_V1_FIELD_COUNT: usize = rules::LEGACY_V1_FIELD_COUNT as usize;

pub use rules::{MAX_LEASE_ROWS, MAX_SESSION_ID_BYTES};

impl CoreStore {
    // formal: core — Clear the caller's evidence only when the lease read returned no refusal. | MongoDB cursor | Forward the existing refusal observation. | sandbox_storage::desktop_lease_evidence::rules::desktop_lease_clear
    pub async fn desktop_leases_clear(
        &self,
        sandbox: &SandboxId,
        observed_at: &str,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let refusal = self
            .desktop_lease_refusal(sandbox, observed_at, session)
            .await?;
        Ok(desktop_lease_clear(refusal))
    }

    // formal: core — Apply the checked clock and local-session gate before querying the existing cursor. | MongoDB cursor and local session registry | Keep cursor and row decoder errors and stop at the first checked refusal. | sandbox_storage::desktop_lease_evidence::rules::desktop_query_readiness
    pub async fn desktop_lease_refusal(
        &self,
        sandbox: &SandboxId,
        observed_at: &str,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Refusal>> {
        let observed_at_ms = match desktop_query_readiness(
            stamp_ms(observed_at),
            || has_open_desktop_session(sandbox),
            ("invalid_observation", Refusal::InvalidActivityTime),
            ("local_session", Refusal::OpenSession),
        ) {
            Ok(observed_at_ms) => observed_at_ms,
            Err((reason, refusal)) => return Ok(blocked(reason, refusal)),
        };
        // An expiry predicate could omit corrupt rows. Bound the complete metadata
        // set instead, with the extra row proving when the limit was exceeded.
        let mut rows = self
            .sandbox_sessions()
            .find(doc! {"sandbox_id": sandbox.as_str()})
            .hint(Hint::Name(EXPIRY_INDEX.into()))
            .limit(MAX_LEASE_ROWS + 1)
            .projection(projection())
            .session(&mut *session)
            .await?;
        let mut seen = 0;
        while rows.advance(&mut *session).await? {
            let Some(next) = desktop_scan_row(seen) else {
                return Ok(blocked("lease_bound", Refusal::SessionEvidenceUnclear));
            };
            seen = next;
            let row = rows.deserialize_current()?;
            if let Some((reason, refusal)) = desktop_row_refusal(
                expired(&row, sandbox, observed_at_ms),
                ("live_lease", Refusal::OpenSession),
                ("indeterminate_lease", Refusal::SessionEvidenceUnclear),
            ) {
                return Ok(blocked(reason, refusal));
            }
        }
        Ok(None)
    }
}

// formal: blocked — Encode the fixed expiry fields, stored field count and observed database clock. | BSON Document | No choice here. Every name and expression is a constant. | desktop_lease_evidence::the_lease_projection_counts_the_stored_fields
pub fn projection() -> Document {
    doc! {
        "sandbox_id": 1, "document_schema_version": 1, "lease_expires_at": 1,
        "issued_at_ms": 1, "expires_at_ms": 1, "epoch": 1, "runtime_id": 1, "boot_id": 1,
        "database_now": "$$NOW",
        "stored_field_count": {"$size": {"$objectToArray": "$$ROOT"}},
    }
}

// formal: blocked — Decode the retained BSON and the ownership before comparing identity, shape, timestamps and both clocks. | BSON and the DesktopOwnership decoder | Decided by desktop_lease_identity, desktop_lease_shape, desktop_lease_authority and desktop_lease_expiry in sandbox_storage::desktop_lease_evidence::rules. | desktop_lease_evidence::desktop_evidence_distinguishes_null_boot_from_missing_or_malformed_fields
pub fn expired(row: &Document, sandbox: &SandboxId, observed_at_ms: i64) -> Option<bool> {
    // Mongo's equality predicate can also match an array containing the parent ID.
    let session_id = row.get_str("_id").ok()?;
    if !desktop_lease_identity(
        sandbox.as_str(),
        row.get_str("sandbox_id").ok(),
        Some(session_id),
    ) {
        return None;
    }
    let version = match row.get("document_schema_version") {
        None => ObservedVersion::Missing,
        Some(Bson::Int32(version)) => ObservedVersion::Integer(i64::from(*version)),
        Some(Bson::Int64(version)) => ObservedVersion::Integer(*version),
        Some(_) => ObservedVersion::Other,
    };
    let expiry = stamp_ms(row.get_str("lease_expires_at").ok()?)?;
    // A projection can hide unknown fields from the exact legacy shape check.
    let stored_fields = row.get_i32("stored_field_count").ok();
    let exclusive_fields = [
        "issued_at_ms",
        "expires_at_ms",
        "epoch",
        "runtime_id",
        "boot_id",
    ]
    .map(|field| row.contains_key(field));
    let database_now = row.get_datetime("database_now").ok()?.timestamp_millis();
    match desktop_lease_shape_from_fields(
        version,
        DOCUMENT_SCHEMA_VERSION,
        stored_fields,
        &exclusive_fields,
    ) {
        LeaseShape::Legacy => {
            return desktop_lease_expiry(expiry, observed_at_ms, database_now, None)
        }
        LeaseShape::Invalid => return None,
        LeaseShape::Exclusive => {}
    }
    let observed = desktop_lease_authority(
        row.get_str("runtime_id").ok(),
        match row.get("boot_id") {
            Some(Bson::Null) => Some(None),
            Some(Bson::String(id)) => Some(Some(id.as_str())),
            _ => None,
        },
        row.get_i64("epoch").ok(),
        row.get_i64("issued_at_ms").ok(),
        row.get_i64("expires_at_ms").ok(),
    )?;
    let authority = DesktopOwnership {
        sandbox_id: sandbox.to_string(),
        session_id: session_id.to_owned(),
        runtime_id: observed.runtime.to_owned(),
        boot_id: observed.boot.map(str::to_owned),
        epoch: observed.epoch,
        issued_at_ms: observed.issued,
        expires_at_ms: observed.expires,
    };
    authority.validate().ok()?;
    desktop_lease_expiry(
        expiry,
        observed_at_ms,
        database_now,
        Some((authority.issued_at_ms, authority.expires_at_ms)),
    )
}

// formal: blocked — Record the already selected refusal and return that same value. | tracing | No choice here. Decided by desktop_query_readiness, desktop_scan_row and desktop_row_refusal in sandbox_storage::desktop_lease_evidence::rules. | desktop_lease_evidence::an_invalid_clock_blocks_without_reading_a_lease
fn blocked(reason: &'static str, refusal: Refusal) -> Option<Refusal> {
    tracing::debug!(parent: None, reason, "desktop session evidence prevents inactivity pause");
    Some(refusal)
}

#[cfg(test)]
mod tests;
