use cma_am_mongo_primitives::guarded::{
    check_fence, lifecycle_admission_filter, FenceCheck, GuardedWriteError,
};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{
    apply_sandbox_runtime_loss, precheck_runtime_loss_agents, precheck_sandbox_runtime_loss,
    SandboxRuntimeLossApplication, SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
    SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentLogEntry, Sandbox, SandboxEvent};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

use super::super::agent_log_integrity::TransactionLogError;
use super::super::lifecycle_execution::LifecycleLoadError;
use super::super::native_retirement_action::{self, RetirementAction};
use super::super::sandbox_events::{
    append_in_transaction, validate_in_transaction, TransactionEventError,
};
use super::super::sandbox_mongo::{
    record_bson, signed, unsigned, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use super::super::sandboxes::{read_sandbox, sandbox_replacement_fields};
use super::agents::{
    load_agents, native_revive_lease, prepare_revive_children, publish_agents, AgentPublications,
    RetiredStopReceipt,
};
use super::telemetry::measure;
use crate::store::sandbox_controls::atomic_pause_revive::{
    retained_command_epoch, retained_revive_fields, RETAINED_OPERATION_RESET_FIELDS,
};

mod scoped;
pub(super) use scoped::{apply_scoped, confirm_loss_member};

#[derive(Debug)]
pub(super) enum ApplyError {
    EventSequenceConflict,
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<GuardedWriteError> for ApplyError {
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Invalid(message) => {
                Self::Domain(SandboxStoreError::Corrupt(message))
            }
            GuardedWriteError::Mongo(error) => Self::Driver(error),
        }
    }
}

impl From<LifecycleLoadError> for ApplyError {
    fn from(error: LifecycleLoadError) -> Self {
        match error {
            LifecycleLoadError::Domain(error) => Self::Domain(error),
            LifecycleLoadError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionEventError> for ApplyError {
    fn from(error: TransactionEventError) -> Self {
        match error {
            TransactionEventError::Domain(error) => Self::Domain(error),
            TransactionEventError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionLogError> for ApplyError {
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

#[derive(Clone)]
pub(super) struct RecoveryReceipt {
    pub(super) segmented: Vec<crate::store::agent_log_segments::writer_commit::Recorded>,
    pub(super) sandbox: Sandbox,
    pub(super) agents: Vec<Agent>,
    pub(super) logs: Vec<AgentLogEntry>,
    pub(super) retired_stops: std::collections::BTreeMap<layer2_core::AgentId, RetiredStopReceipt>,
    pub(super) events: Vec<SandboxEvent>,
    pub(super) outcome: SandboxRuntimeLossOutcome,
    revive_admission: Option<Document>,
}

impl RecoveryReceipt {
    pub(super) fn matches_revive_admission(&self, row: Option<&Document>) -> bool {
        self.revive_admission.as_ref().is_none_or(|admission| {
            row.is_some_and(|row| {
                admission
                    .iter()
                    .all(|(field, value)| field == "record" || row.get(field) == Some(value))
                    && RETAINED_OPERATION_RESET_FIELDS
                        .iter()
                        .all(|field| !row.contains_key(*field))
            })
        })
    }
}

pub(super) enum RecoveryApplication {
    Persist(Box<RecoveryReceipt>),
    Complete(SandboxRuntimeLossOutcome),
}

pub(super) async fn apply(
    store: &MongoSandboxStore,
    request: &SandboxRuntimeLossRequest,
    retirement: Option<&RetirementAction>,
    session: &mut ClientSession,
) -> Result<RecoveryApplication, ApplyError> {
    let document = measure("sandbox_read", async {
        store
            .sandboxes
            .find_one(doc! { "_id": request.sandbox_id.as_str() })
            .session(&mut *session)
            .await
    })
    .await
    .map_err(ApplyError::Driver)?
    .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let current = read_sandbox(&document).map_err(ApplyError::Domain)?;
    validate_retirement(&document, &current, request, retirement)?;
    if store.runtime_loss_bounded_proof_enabled {
        if let Some(outcome) =
            precheck_sandbox_runtime_loss(&current, request).map_err(ApplyError::Domain)?
        {
            return Ok(RecoveryApplication::Complete(outcome));
        }
    }
    let last_seq = document
        .get_i64("last_seq")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        .and_then(|seq| unsigned(seq, "sandbox event sequence").map_err(SandboxStoreError::Corrupt))
        .map_err(ApplyError::Domain)?;
    let rows = if store.runtime_loss_bounded_proof_enabled {
        let agents = measure(
            "agent_rows",
            super::super::lifecycle_execution::load_sandbox_agents(store, &current.id, session),
        )
        .await?;
        super::telemetry::agent_counts(&agents);
        if let Some(outcome) =
            precheck_runtime_loss_agents(&current, &agents, request).map_err(ApplyError::Domain)?
        {
            return Ok(RecoveryApplication::Complete(outcome));
        }
        super::agents::validate_agents(store, agents, session).await?
    } else {
        load_agents(store, &current.id, session).await?
    };
    let evidence = rows
        .iter()
        .map(|(agent, source)| (agent.clone(), source.through()))
        .collect::<Vec<_>>();
    validate_retirement_children(&current, &evidence, retirement)?;
    let mut mutation = match apply_sandbox_runtime_loss(&current, &evidence, request)
        .map_err(ApplyError::Domain)?
    {
        SandboxRuntimeLossApplication::Complete(outcome) => {
            return Ok(RecoveryApplication::Complete(outcome))
        }
        SandboxRuntimeLossApplication::Persist(mutation) => mutation,
    };
    prepare_revive_children(&mut mutation, &evidence, request)?;
    let published = measure(
        "agent_writes",
        publish_agents(store, &current, rows, &mutation.agents, request, session),
    )
    .await?;
    persist_sandbox(
        store, request, retirement, &current, &document, last_seq, *mutation, published, session,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn persist_sandbox(
    store: &MongoSandboxStore,
    request: &SandboxRuntimeLossRequest,
    retirement: Option<&RetirementAction>,
    current: &Sandbox,
    row: &Document,
    last_seq: u64,
    mutation: layer2_core::sandbox::store::SandboxRuntimeLossMutation,
    published: AgentPublications,
    session: &mut ClientSession,
) -> Result<RecoveryApplication, ApplyError> {
    measure(
        "event_validation",
        validate_in_transaction(store, &current.id, last_seq, session),
    )
    .await
    .map_err(|error| match error {
        TransactionEventError::Domain(SandboxStoreError::SequenceConflict) => {
            ApplyError::EventSequenceConflict
        }
        other => other.into(),
    })?;
    measure("sandbox_writes", async {
        let retirement_filter = match retirement {
            Some(action) => record_bson(action)
                .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
            None => mongodb::bson::Bson::Document(doc! {"$exists": false}),
        };
        let predecessor_lease = match row.get("op_lease") {
            Some(Bson::Null) => Bson::Document(doc! { "$type": "null" }),
            Some(lease) => lease.clone(),
            None => Bson::Document(doc! { "$exists": false }),
        };
        let mut revive_admission = None;
        let mut fields = sandbox_replacement_fields(&mutation.sandbox).map_err(ApplyError::Domain)?;
        let next_lease = mutation.sandbox.operation_lease();
        if next_lease != current.operation_lease() {
            fields.insert("op_lease", record_bson(&next_lease)
                .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?);
        }
        if let Some(image) = &mutation.recovery_image {
            let operation = mutation.sandbox.in_flight_operation()
                .filter(|lease| lease.op_kind == MajorOpKind::ReviveSandbox)
                .ok_or_else(|| {
                    ApplyError::Domain(SandboxStoreError::Corrupt("recovery operation is absent".into()))
                })?;
            fields.insert(super::RUNTIME_LOSS_IMAGE, doc! {
                "operation_id": &operation.op_id,
                "image": image,
            });
        }
        if let Some(lease) = native_revive_lease(&mutation.sandbox, request) {
            let epoch = retained_command_epoch(row).map_err(admission_error)?;
            let mut admission = retained_revive_fields(row, current, &mutation.sandbox, lease, epoch).map_err(admission_error)?;
            admission.insert("op_lease", record_bson(lease).map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?);
            fields.extend(admission.clone());
            revive_admission = Some(admission);
        } else if let Some(lease) = mutation
            .sandbox
            .in_flight_operation()
            .filter(|lease| lease.op_kind == MajorOpKind::ReviveSandbox)
        {
            let admission = non_native_revive_fields(row, &mutation.sandbox, lease)?;
            fields.extend(admission.clone());
            revive_admission = Some(admission);
        }
        let mut change = crate::store::work_lease_update::replacement(fields);
        if revive_admission.is_some() {
            change.push(doc! {"$unset": RETAINED_OPERATION_RESET_FIELDS.to_vec()});
        }
        if mutation.recovery_image.is_none() {
            change.push(doc! {"$unset": super::RUNTIME_LOSS_IMAGE});
        }
        if retirement.is_some() {
            change.push(doc! {"$unset": [native_retirement_action::FIELD, native_retirement_action::OBSERVATION]});
        }
        let mut predicate = doc! {
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "channel_reuse_cleanup_execution": { "$exists": false },
            native_retirement_action::FIELD: retirement_filter,
            "revision": signed(mutation.expected_revision, "runtime-loss Sandbox revision")
                .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
            "op_lease": predecessor_lease,
            "record.runtime": record_bson(&request.expected_runtime)
                .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
            "last_seq": signed(last_seq, "runtime-loss Sandbox event sequence")
                .map_err(|_| ApplyError::Domain(SandboxStoreError::SequenceConflict))?,
        };
        if revive_admission.is_some() {
            predicate.insert(
                "owner_epoch",
                row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
            );
        }
        match store
            .guarded_recovery_replacement(session, current, predicate, change)
            .await?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => {
                tracing::debug!(
                    sandbox_id = %current.id,
                    "Runtime loss publication lost its lifecycle fence"
                );
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            FenceCheck::Superseded => {
                return Ok(RecoveryApplication::Complete(SandboxRuntimeLossOutcome::Superseded));
            }
        }
        crate::store::sandbox_usage::save::record_saved(
            store,
            session,
            &mutation.sandbox,
            current.revision,
        )
        .await?;
        let mut events = Vec::with_capacity(mutation.events.len());
        for kind in mutation.events {
            events.push(
                append_in_transaction(
                    store,
                    session,
                    &current.id,
                    request.observed_at.clone(),
                    kind,
                )
                .await?,
            );
        }
        Ok(RecoveryApplication::Persist(Box::new(RecoveryReceipt {
            segmented: Vec::new(),
            sandbox: mutation.sandbox,
            agents: published.agents,
            logs: published.logs,
            retired_stops: published.retired_stops,
            events,
            outcome: mutation.outcome,
            revive_admission,
        })))
    })
    .await
}

fn non_native_revive_fields(
    row: &Document,
    next: &Sandbox,
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> Result<Document, ApplyError> {
    let shard_id = i32::from(layer2_core::sandbox_shard_id(next.id.as_str()));
    let shard_matches = |value: &Bson| match value {
        Bson::Int32(actual) => *actual == shard_id,
        Bson::Int64(actual) => *actual == i64::from(shard_id),
        _ => false,
    };
    if row
        .get("shard_id")
        .is_some_and(|value| value != &Bson::Null && !shard_matches(value))
    {
        return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
            "Sandbox shard disagrees with its identity".into(),
        )));
    }
    let epoch = retained_command_epoch(row).map_err(admission_error)?;
    let epoch = signed(epoch, "owner epoch")
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
    let generation = signed(
        next.lifecycle.runtime_generation_high_water,
        "runtime generation",
    )
    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
    let claim = next
        .lifecycle
        .home
        .as_ref()
        .filter(|home| !home.released && home.receipt.is_some())
        .and_then(|home| home.retained_native_claim())
        .map(|claim| {
            Bson::Document(doc! {
                "uid": &claim.uid,
                "resource_version": &claim.resource_version,
            })
        })
        .unwrap_or(Bson::Null);
    Ok(doc! {
        "op_lease": record_bson(lease)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
        "shard_id": shard_id,
        "owner_epoch": if epoch == 0 { Bson::Null } else { Bson::Int64(epoch) },
        "runtime_generation": generation,
        "op_attempt": 0_i64,
        "op_quiescence_target": {
            "kind": "allocation",
            "allocation_id": next.id.as_str(),
            "claim": claim,
            "controller": Bson::Null,
        },
    })
}

fn admission_error(error: crate::store::sandbox_transactions::ApplyError) -> ApplyError {
    match error {
        crate::store::sandbox_transactions::ApplyError::Domain(error) => ApplyError::Domain(error),
        crate::store::sandbox_transactions::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}

#[cfg(test)]
mod tests;

impl MongoSandboxStore {
    pub(crate) async fn guarded_recovery_replacement(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        predicate: Document,
        change: Vec<Document>,
    ) -> Result<FenceCheck, GuardedWriteError> {
        let predecessor = current.operation_lease().map(|lease| lease.op_fence);
        let filter = lifecycle_admission_filter(
            current.id.as_str(),
            predecessor,
            current.status.as_str(),
            predicate,
        )?;
        let advanced = self
            .sandboxes
            .update_one(crate::store::work_schema::query(filter), change)
            .session(&mut *session)
            .await?;
        if advanced.matched_count == 1 {
            return Ok(FenceCheck::Current);
        }
        // A numbered lease always has a positive fence. An intervening
        // admission is stale even when the original observation had no lease.
        match check_fence(
            &self.sandboxes,
            session,
            current.id.as_str(),
            predecessor.unwrap_or(0),
        )
        .await?
        {
            FenceCheck::StaleFence => Ok(FenceCheck::StaleFence),
            FenceCheck::Current | FenceCheck::Superseded => Ok(FenceCheck::Superseded),
        }
    }
}

fn validate_retirement(
    row: &mongodb::bson::Document,
    parent: &Sandbox,
    request: &SandboxRuntimeLossRequest,
    retirement: Option<&RetirementAction>,
) -> Result<(), ApplyError> {
    let current = native_retirement_action::action_from(row).map_err(ApplyError::Domain)?;
    if current.as_ref() != retirement
        || retirement
            .is_some_and(|action| !request.native_retirement_finality || !action.matches(parent))
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(())
}

fn validate_retirement_children(
    parent: &Sandbox,
    evidence: &[(Agent, u64)],
    retirement: Option<&RetirementAction>,
) -> Result<(), ApplyError> {
    if let Some(action) = retirement {
        let agents = evidence
            .iter()
            .map(|(agent, _)| agent.clone())
            .collect::<Vec<_>>();
        if !action.covers(parent, &agents).map_err(ApplyError::Domain)? {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(())
}

impl MongoSandboxStore {
    pub(crate) async fn recover_registered_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        super::validate_sandbox_runtime_loss_request(&request)?;
        super::recover(self, request, None, false, Some(scope)).await
    }
}
