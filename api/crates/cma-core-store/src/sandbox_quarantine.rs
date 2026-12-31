//! Hold damaged retained Sandboxes in place for operator repair.

use cma_kit_mongo::transactions::is_transient;
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    Collection,
};
use sha2::{Digest, Sha256};

use crate::sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS;
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::envelope;

pub const FIELD: &str = "retained_sandbox_quarantine";

pub fn contains(row: &Document) -> bool {
    row.contains_key(FIELD)
}

pub fn exclude(mut filter: Document) -> Document {
    filter.insert(FIELD, doc! {"$exists": false});
    filter
}

/// The parts of the caller: the row decoder, the claim of an account erasure and the reports.
#[derive(Clone, Copy)]
pub struct QuarantineParts {
    /// Decode a complete Sandbox row.
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    /// The field that an account erasure claims a row with.
    pub claim_field: &'static str,
    /// Add the absence of that claim to a filter.
    pub without_claim: fn(Document) -> Document,
    /// Report a row that stays in place without a mark.
    pub log_held_document: fn(&str, Option<&Bson>),
    /// Report a driver failure. The flag tells that the write can be stored.
    pub report_failure: fn(&Error, bool),
    /// Report that every attempt was lost to another writer.
    pub report_contention: fn(),
}

/// The cursor establishes the candidate. Decode again in the write transaction
/// so a concurrent repair cannot be mistaken for the corrupt snapshot.
pub async fn retained(
    rows: &Collection<Document>,
    row: Document,
    parts: QuarantineParts,
) -> Result<Option<Sandbox>, String> {
    if contains(&row) {
        return Ok(None);
    }
    if let Ok(sandbox) = (parts.read_sandbox)(&row) {
        return Ok(Some(sandbox));
    }
    let id = row
        .get("_id")
        .ok_or("retained Sandbox is missing its Mongo identity")?;
    let identity = doc! {"_id": {"$eq": id}};
    let quarantine_filter = (parts.without_claim)(exclude(identity.clone()));
    let identity_hash = format!("{:x}", Sha256::digest(id.to_string().as_bytes()));
    let marker =
        doc! {"reason": "invalid_retained_sandbox", "detected_at": layer2_core::now_rfc3339()};
    let update = doc! {"$set": { (FIELD): marker }};
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = rows.client().start_session().await.map_err(|error| {
            quarantine_io(
                parts,
                &error,
                false,
                "cannot start retained Sandbox quarantine session",
            )
        })?;
        if let Err(error) = start_transaction(&mut session).await {
            if is_transient(&error) {
                continue;
            }
            return Err(quarantine_io(
                parts,
                &error,
                false,
                "cannot start retained Sandbox quarantine transaction",
            ));
        }
        let current = match rows
            .find_one(exclude(identity.clone()))
            .session(&mut session)
            .await
        {
            Ok(current) => current,
            Err(error) if is_transient(&error) => {
                let _ = session.abort_guarded().await;
                continue;
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(quarantine_io(
                    parts,
                    &error,
                    false,
                    "cannot recheck retained Sandbox before quarantine",
                ));
            }
        };
        let Some(current) = current else {
            let _ = session.abort_guarded().await;
            return Ok(None);
        };
        // An older reader cannot establish corruption in an unknown envelope.
        if envelope::require(&current).is_err() {
            let _ = session.abort_guarded().await;
            (parts.log_held_document)("sandboxes", Some(id));
            return Ok(None);
        }
        if let Ok(sandbox) = (parts.read_sandbox)(&current) {
            let _ = session.abort_guarded().await;
            return Ok(Some(sandbox));
        }
        if current.contains_key(parts.claim_field) {
            let _ = session.abort_guarded().await;
            // A claimed hierarchy may already have lost descendants. Leave
            // the operation intact and report this as a distinct repair case.
            tracing::error!(
                alert = "CmaClaimedSandboxQuarantineDeferred",
                sandbox_identity_sha256 = %identity_hash,
                "retained Sandbox needs repair during account erasure"
            );
            metrics::counter!("cma_claimed_sandbox_quarantine_deferred_total").increment(1);
            return Ok(None);
        }
        match rows
            .update_one(quarantine_filter.clone(), update.clone())
            .session(&mut session)
            .await
        {
            Ok(result) if result.matched_count == 1 => {}
            Ok(_) => {
                let _ = session.abort_guarded().await;
                continue;
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                if is_transient(&error) {
                    continue;
                }
                return Err(quarantine_io(
                    parts,
                    &error,
                    true,
                    "cannot quarantine retained Sandbox",
                ));
            }
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                // Never put the original BSON, owner, or decoder output into telemetry.
                tracing::error!(
                    alert = "CmaRetainedSandboxQuarantined",
                    sandbox_identity_sha256 = %identity_hash,
                    "retained Sandbox quarantined during startup"
                );
                metrics::counter!("cma_retained_sandbox_quarantines_total").increment(1);
                return Ok(None);
            }
            CommitOutcome::Retry(_) | CommitOutcome::Unknown(_) => continue,
            CommitOutcome::Failed(error) => {
                return Err(quarantine_io(
                    parts,
                    &error,
                    true,
                    "cannot commit retained Sandbox quarantine",
                ));
            }
        }
    }
    (parts.report_contention)();
    Err("retained Sandbox changed during quarantine".into())
}

fn quarantine_io(
    parts: QuarantineParts,
    error: &Error,
    ambiguous_write: bool,
    message: &str,
) -> String {
    (parts.report_failure)(error, ambiguous_write);
    message.into()
}
