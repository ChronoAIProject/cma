//! Publication and exact receipt for original callers on an adopted Agent.
use super::{
    rules::{adoption_fits, stored_exactly},
    *,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::agent_log_segments::{
    capture::{capture_transaction, rules::database_matches},
    writer_readback,
    writer_reconcile::Outcome,
};

#[derive(Clone)]
pub struct Recorded {
    /// The database that holds the publication. In another one it never matches.
    pub database: String,
    pub operation: PublicationIdentity,
    pub publication: Publication,
    pub next: Agent,
    pub logs: Vec<AgentLogEntry>,
    pub latest_before: Option<AgentLogEntry>,
}

impl Recorded {
    // formal: core — Recognize only the same recorded publication in the same database. | Typed receipt equality | Reconcile the original result on the caller's snapshot. | agent_log_segments::writer_commit::rules::stored_exactly
    pub async fn matches<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        session: &mut mongodb::ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        if !database_matches(&self.database, &store.agents.namespace().db) {
            return Ok(false);
        }
        let recorded = writer_readback::reconcile(
            store,
            &self.operation,
            &self.next,
            &self.logs,
            &self.publication.result_digest,
            session,
        )
        .await?;
        let recorded = match &recorded {
            Outcome::Recorded(actual) => Some(actual.as_ref()),
            Outcome::Unknown => None,
        };
        Ok(stored_exactly(
            recorded,
            &self.publication,
            <Publication as PartialEq>::eq,
        ))
    }
}

/// Domain validation and other aggregate writes may follow scope release. Any
/// failure must abort this same transaction; the root alone commits it.
// formal: core — Capture the current source in the caller's transaction and publish on it. | agent_log_segments::writer_commit::rules::adoption_fits
pub async fn publish_existing<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    input: PublicationInput<'_>,
    aggregate: AggregateUpdate,
) -> Result<Recorded, TransactionLogError> {
    let captured = capture_transaction(store, input.current, scope).await?;
    publish_captured(store, scope, &captured, input, aggregate).await
}

/// Reuse a caller's already captured source without repeating its bounded reads.
/// Preparation still proves that it belongs to this exact transaction scope.
// formal: core — Publish on the supplied capture without an adoption. | agent_log_segments::writer_commit::rules::adoption_fits
pub async fn publish_captured<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    captured: &CapturedLog<TransactionIdentity>,
    input: PublicationInput<'_>,
    aggregate: AggregateUpdate,
) -> Result<Recorded, TransactionLogError> {
    publish_prepared(store, scope, captured, input, aggregate, None).await
}

/// Publish original domain work with an optional completed legacy bootstrap.
// formal: core — Adopt only a legacy log and publish an adopted one without an adoption. | MongoDB driver | Check the capture, admit a needed rollover, then prepare and persist in the caller's transaction. | agent_log_segments::writer_commit::rules::adoption_fits
pub async fn publish_prepared<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    captured: &CapturedLog<TransactionIdentity>,
    input: PublicationInput<'_>,
    aggregate: AggregateUpdate,
    adoption: Option<(&BootstrapPlan, &Admission)>,
) -> Result<Recorded, TransactionLogError> {
    captured.validate_transaction(store, scope)?;
    if !adoption_fits(captured.format(), adoption.as_ref()) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let rollover =
        planning::admit_rollover(store, scope, captured, &input, adoption.as_ref()).await?;
    let operation = input.operation.clone();
    let next = input.next.clone();
    let logs = input.logs.to_vec();
    let latest_before = captured.latest_entry().cloned();
    let (bootstrap, admission) = match adoption {
        Some((bootstrap, admission)) => (Some(bootstrap), Some(admission)),
        None => (None, rollover.as_ref()),
    };
    let plan = prepare(store, scope, captured, input, bootstrap, admission).await?;
    let publication = persist(store, scope, plan, aggregate).await?;
    Ok(Recorded {
        database: store.agents.namespace().db,
        operation,
        publication,
        next,
        logs,
        latest_before,
    })
}
