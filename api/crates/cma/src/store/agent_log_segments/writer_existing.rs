//! Publication and exact receipt for original callers on an adopted Agent.
use super::*;
use crate::store::agent_log_segments::{
    capture::{self, CapturedFormat},
    writer_admission::{self, AdmissionKind},
    writer_plan, writer_reconcile,
};

#[derive(Clone)]
pub(in crate::store) struct Recorded {
    database: String,
    pub operation: PublicationIdentity,
    pub publication: Publication,
    pub next: Agent,
    pub logs: Vec<AgentLogEntry>,
    pub latest_before: Option<AgentLogEntry>,
}

impl Recorded {
    pub async fn matches(
        &self,
        store: &MongoSandboxStore,
        session: &mut mongodb::ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        if self.database != store.agents.namespace().db {
            return Ok(false);
        }
        Ok(matches!(writer_reconcile::reconcile(
            store, &self.operation, &self.next, &self.logs,
            &self.publication.result_digest, session,
        ).await?, writer_reconcile::Outcome::Recorded(actual) if *actual == self.publication))
    }
}

/// Domain validation and other aggregate writes may follow scope release. Any
/// failure must abort this same transaction; the root alone commits it.
pub(in crate::store) async fn publish_existing(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    input: PublicationInput<'_>,
    aggregate: AggregateUpdate,
) -> Result<Recorded, TransactionLogError> {
    let captured = capture::capture_transaction(store, input.current, scope).await?;
    publish_captured(store, scope, &captured, input, aggregate).await
}

/// Reuse a caller's already captured source without repeating its bounded reads.
/// Preparation still proves that it belongs to this exact transaction scope.
pub(in crate::store) async fn publish_captured(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    captured: &CapturedLog,
    input: PublicationInput<'_>,
    aggregate: AggregateUpdate,
) -> Result<Recorded, TransactionLogError> {
    publish_prepared(store, scope, captured, input, aggregate, None).await
}

/// Publish original domain work with an optional completed legacy bootstrap.
pub(in crate::store) async fn publish_prepared(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    captured: &CapturedLog,
    input: PublicationInput<'_>,
    aggregate: AggregateUpdate,
    adoption: Option<(&BootstrapPlan, &Admission)>,
) -> Result<Recorded, TransactionLogError> {
    captured.validate_transaction(store, scope)?;
    if (captured.format() == CapturedFormat::Legacy) != adoption.is_some() {
        return Err(SandboxStoreError::Conflict.into());
    }
    // Rollover admission is serialized with the gate and consumed in this same
    // transaction. Existing-segment appends require no new activation admission.
    let rollover = if adoption.is_none()
        && input.capacity == crate::store::agent_log_integrity::AppendCapacity::Normal
        && writer_plan::needs_normal_rollover(
            captured.active_head(),
            input.logs,
            input.current.conversation.active_turn,
        )? {
        Some(
            writer_admission::admit(
                &store.client.database(&store.agents.namespace().db),
                input.current,
                input.operation,
                AdmissionKind::Rollover,
                &layer2_core::now_rfc3339(),
                scope.session(),
            )
            .await?,
        )
    } else {
        None
    };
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
