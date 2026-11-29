//! Wake the parent at the durable publication boundary of its last Agent stop.
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::work_retry::WorkRetryFailure;
use layer2_core::sandbox::RetirementCredentialRecovery;
use layer2_core::sandbox::{AgentStatus, Sandbox, SandboxEvent, SandboxEventKind, SandboxWorkStep};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::agents::LIVE_STATUSES;
use super::sandbox_events::TransactionEventError;
use super::sandbox_mongo::{signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::sandboxes::read_sandbox;

const STOPPED: &str = "9999-12-31T23:59:59Z";
pub(super) const LEASE_WAKE: &str = "retirement_last_agent_stop_fence";

pub(super) async fn after_agent_stop(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    event: &SandboxEvent,
) -> Result<bool, TransactionEventError> {
    if !store.retirement_stop_wake_enabled
        || !matches!(event.kind, SandboxEventKind::AgentStatusChanged {
            from, to: AgentStatus::Stopped, ..
        } if from.is_live())
    {
        return Ok(false);
    }

    let filter = super::work_claim_authority::without_ledger_maintenance(doc! {
        "_id": event.sandbox_id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "status": "retiring",
        "record.work.step.kind": "stop_agents",
        "work_ready_at": { "$lt": STOPPED },
    });
    let filter = super::work_schema::query(super::sandbox_quarantine::exclude(filter));
    let Some(row) = store
        .sandboxes
        .find_one(filter.clone())
        .session(&mut *session)
        .await
        .map_err(TransactionEventError::Driver)?
    else {
        return Ok(false);
    };
    let sandbox = read_sandbox(&row).map_err(TransactionEventError::Domain)?;
    if !refreshable(&sandbox)
        || (sandbox.work.lease.is_none() && sandbox.work.ready_at <= event.appended_at)
    {
        return Ok(false);
    }
    // Agent stops also append to this Sandbox document in the same transaction.
    // Concurrent stops therefore serialize, and the last one sees the earlier
    // commits even when the original attempts started in separate snapshots.
    let live = store
        .agents
        .find_one(doc! {
            "sandbox_id": sandbox.id.as_str(), "status": { "$in": LIVE_STATUSES },
        })
        .projection(doc! { "_id": 1 })
        .session(&mut *session)
        .await
        .map_err(TransactionEventError::Driver)?;
    if live.is_some() {
        return Ok(false);
    }

    let ready = sandbox.work.lease.is_none();
    let fields = if let Some(lease) = &sandbox.work.lease {
        // Preserve the live claim. Its retry transaction can consume this wake
        // even if the Agent stopped after the worker checked its live children.
        doc! { LEASE_WAKE: number(lease.fence)? }
    } else {
        let revision = sandbox
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)
            .map_err(TransactionEventError::Domain)?;
        doc! {
            "revision": number(revision)?,
            "record.revision": number(revision)?,
            "work_ready_at": &event.appended_at,
            "record.work.ready_at": &event.appended_at,
        }
    };
    let result = store
        .sandboxes
        .update_one(filter, doc! { "$set": fields })
        .session(session)
        .await
        .map_err(TransactionEventError::Driver)?;
    if result.matched_count != 1 {
        return Err(TransactionEventError::Domain(SandboxStoreError::Conflict));
    }
    Ok(ready)
}

pub(super) struct RetryWake {
    ready_at: String,
    recovery: Option<RetirementCredentialRecovery>,
}

impl RetryWake {
    pub(super) fn apply(&self, sandbox: &mut Sandbox) {
        sandbox.work.ready_at.clone_from(&self.ready_at);
        sandbox.work.retirement_credential_recovery = self.recovery;
    }
}

pub(super) fn retry_due(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Sandbox,
    next: &Sandbox,
    event: &SandboxEventKind,
    at: &str,
) -> Option<RetryWake> {
    let fence = current.work.lease.as_ref()?.fence;
    let SandboxEventKind::WorkStepFailed {
        step: SandboxWorkStep::StopAgents,
        failure,
    } = event
    else {
        return None;
    };
    if !store.retirement_stop_wake_enabled
        || !refreshable(current)
        || next.work.lease.is_some()
        || !eligible(next)
        || next.work.ready_at.as_str() <= at
        || row
            .get_i64(LEASE_WAKE)
            .ok()
            .and_then(|fence| u64::try_from(fence).ok())
            != Some(fence)
        || failure.class != "retryable_transient"
    {
        return None;
    }
    // The child stop was committed under this claim. A final observation of
    // live children can be stale even when the claim itself is still current.
    let recovery = if next.retirement_retry_exhausted() {
        if failure.detail != crate::sandbox::worker::AGENTS_STOPPING_DETAIL
            || current.work.attempts < WorkRetryFailure::Waiting.retry_budget()
        {
            return None;
        }
        current.work.retirement_credential_recovery
    } else {
        next.work.retirement_credential_recovery
    };
    Some(RetryWake {
        ready_at: at.to_owned(),
        recovery,
    })
}

fn refreshable(sandbox: &Sandbox) -> bool {
    sandbox.work.ready_at.as_str() < STOPPED && eligible(sandbox)
}

fn eligible(sandbox: &Sandbox) -> bool {
    sandbox.status == layer2_core::sandbox::SandboxStatus::Retiring
        && sandbox.work.step == SandboxWorkStep::StopAgents
        && !sandbox.retirement_archive_pending()
        && sandbox
            .work
            .retirement_credential_recovery
            .as_ref()
            .is_none_or(|recovery| recovery.admitted.is_some())
}

fn number(value: u64) -> Result<i64, TransactionEventError> {
    signed(value, "retirement wake revision or fence")
        .map_err(SandboxStoreError::Corrupt)
        .map_err(TransactionEventError::Domain)
}
