//! Hold damaged retained Sandboxes in place for operator repair.

use layer2_core::sandbox::Sandbox;
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use sha2::{Digest, Sha256};

use super::account_erasure::sandbox_claims;
use super::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, CommitOutcome, TRANSACTION_ATTEMPTS,
};
use super::transaction_terminal::GuardedTerminal as _;
use crate::startup::Dependency;

pub(super) const FIELD: &str = "retained_sandbox_quarantine";

pub(super) fn contains(row: &Document) -> bool {
    row.contains_key(FIELD)
}

pub(super) fn exclude(mut filter: Document) -> Document {
    filter.insert(FIELD, doc! {"$exists": false});
    filter
}

/// The cursor establishes the candidate. Decode again in the write transaction
/// so a concurrent repair cannot be mistaken for the corrupt snapshot.
pub(super) async fn retained(
    rows: &Collection<Document>,
    row: Document,
) -> Result<Option<Sandbox>, String> {
    if contains(&row) {
        return Ok(None);
    }
    if let Ok(sandbox) = super::sandboxes::read_sandbox(&row) {
        return Ok(Some(sandbox));
    }
    let id = row
        .get("_id")
        .ok_or("retained Sandbox is missing its Mongo identity")?;
    let identity = doc! {"_id": {"$eq": id}};
    let quarantine_filter = sandbox_claims::without_claim(exclude(identity.clone()));
    let identity_hash = format!("{:x}", Sha256::digest(id.to_string().as_bytes()));
    let marker =
        doc! {"reason": "invalid_retained_sandbox", "detected_at": layer2_core::now_rfc3339()};
    let update = doc! {"$set": { (FIELD): marker }};
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = rows.client().start_session().await.map_err(|error| {
            quarantine_io(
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
        if super::work_schema::require(&current).is_err() {
            let _ = session.abort_guarded().await;
            super::schema::log_held_document("sandboxes", Some(id));
            return Ok(None);
        }
        if let Ok(sandbox) = super::sandboxes::read_sandbox(&current) {
            let _ = session.abort_guarded().await;
            return Ok(Some(sandbox));
        }
        if current.contains_key(sandbox_claims::FIELD) {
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
                    &error,
                    true,
                    "cannot commit retained Sandbox quarantine",
                ));
            }
        }
    }
    Dependency::record_startup_io(true);
    Err("retained Sandbox changed during quarantine".into())
}

fn quarantine_io(error: &mongodb::error::Error, ambiguous_write: bool, message: &str) -> String {
    Dependency::observe_bounded_startup_io(error, ambiguous_write);
    message.into()
}
