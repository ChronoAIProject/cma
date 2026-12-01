//! Hold damaged retained Sandboxes in place for operator repair.

use layer2_core::sandbox::store::{SandboxRuntimeLossRequest, SandboxStoreError};
use layer2_core::sandbox::Sandbox;
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection,
};
use sha2::{Digest, Sha256};

use super::account_erasure::sandbox_claims;
use super::sandbox_events::{validate_in_transaction, TransactionEventError};
use super::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, unsigned, CommitOutcome,
    MongoSandboxStore, TRANSACTION_ATTEMPTS,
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

/// The failed recovery has already been aborted. A fresh snapshot must prove
/// the gap against the same parent authority before publishing the hold.
pub(super) async fn event_gap(
    store: &MongoSandboxStore,
    request: &SandboxRuntimeLossRequest,
) -> Result<bool, SandboxStoreError> {
    let mut uncertain = None;
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        match start_transaction(&mut session).await {
            Ok(()) => {}
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        }
        let marker = match mark_event_gap(store, request, &mut session).await {
            Ok(EventGap::Held(saved)) => {
                let _ = session.abort_guarded().await;
                if uncertain.is_some() && uncertain == saved {
                    report_event_gap(request);
                }
                return Ok(true);
            }
            Ok(EventGap::Superseded) => {
                let _ = session.abort_guarded().await;
                return Ok(false);
            }
            Ok(EventGap::Marked(marker)) => marker,
            Err(TransactionEventError::Driver(error)) if is_transient(&error) => {
                let _ = session.abort_guarded().await;
                continue;
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(match error {
                    TransactionEventError::Domain(error) => error,
                    TransactionEventError::Driver(error) => unavailable(error),
                });
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                report_event_gap(request);
                return Ok(true);
            }
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(_) => uncertain = Some(marker),
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    // The last attempt can also lose its commit reply. Give its exact marker
    // one majority read before returning a conflict to the startup retry.
    let row = store
        .sandboxes
        .find_one(doc! {"_id": request.sandbox_id.as_str()})
        .projection(doc! {(FIELD): 1})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(unavailable)?;
    if let Some(saved) = row.as_ref().and_then(|row| row.get(FIELD)) {
        if uncertain.is_some() && saved.as_document() == uncertain.as_ref() {
            report_event_gap(request);
        }
        return Ok(true);
    }
    Err(SandboxStoreError::Conflict)
}

enum EventGap {
    Held(Option<Document>),
    Superseded,
    Marked(Document),
}

async fn mark_event_gap(
    store: &MongoSandboxStore,
    request: &SandboxRuntimeLossRequest,
    session: &mut ClientSession,
) -> Result<EventGap, TransactionEventError> {
    let identity = doc! {"_id": request.sandbox_id.as_str()};
    let Some(row) = store
        .sandboxes
        .find_one(identity.clone())
        .session(&mut *session)
        .await
        .map_err(TransactionEventError::Driver)?
    else {
        return Ok(EventGap::Superseded);
    };
    if let Some(saved) = row.get(FIELD) {
        return Ok(EventGap::Held(saved.as_document().cloned()));
    }
    if row.contains_key(sandbox_claims::FIELD)
        || row.contains_key(super::native_retirement_action::FIELD)
        || row.contains_key("channel_reuse_cleanup_execution")
    {
        return Ok(EventGap::Superseded);
    }
    let current = super::sandboxes::read_sandbox(&row).map_err(TransactionEventError::Domain)?;
    if current.revision != request.expected_revision || current.runtime != request.expected_runtime
    {
        return Ok(EventGap::Superseded);
    }
    let head = row
        .get_i64("last_seq")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        .and_then(|seq| unsigned(seq, "sandbox event sequence").map_err(SandboxStoreError::Corrupt))
        .map_err(TransactionEventError::Domain)?;
    match validate_in_transaction(store, &request.sandbox_id, head, session).await {
        Ok(()) => return Ok(EventGap::Superseded),
        Err(TransactionEventError::Domain(SandboxStoreError::SequenceConflict)) => {}
        Err(error) => return Err(error),
    }
    let incident = layer2_core::DeterministicKeyTree::new(
        request.sandbox_id.as_str(),
        format!("event-gap-at-{head}"),
        request.expected_revision,
    )
    .supervisor_operation_key("sandbox-event-quarantine");
    let marker = doc! {
        "reason": "sandbox_event_sequence_gap",
        "detected_at": &request.observed_at,
        "quarantine_id": incident.as_str(),
    };
    // Event appends advance the parent head in their transaction. Writing the
    // snapshot's parent also fences a concurrent publication or account claim.
    let mut filter = sandbox_claims::without_claim(exclude(identity));
    filter.insert("channel_reuse_cleanup_execution", doc! {"$exists": false});
    filter.insert(
        super::native_retirement_action::FIELD,
        doc! {"$exists": false},
    );
    let changed = store
        .sandboxes
        .update_one(filter, doc! {"$set": {(FIELD): marker.clone()}})
        .session(session)
        .await
        .map_err(TransactionEventError::Driver)?;
    Ok(if changed.matched_count == 1 {
        EventGap::Marked(marker)
    } else {
        EventGap::Superseded
    })
}

fn report_event_gap(request: &SandboxRuntimeLossRequest) {
    let sandbox_identity_sha256 = format!(
        "{:x}",
        Sha256::digest(request.sandbox_id.as_str().as_bytes())
    );
    tracing::error!(
        alert = "CmaRetainedSandboxQuarantined",
        sandbox_identity_sha256,
        reason = "sandbox_event_sequence_gap",
        "retained Sandbox event stream quarantined during startup"
    );
    metrics::counter!("cma_retained_sandbox_event_gap_quarantines_total").increment(1);
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(format!("Sandbox event quarantine: {error}"))
}
