//! Admit owner-approved quiescence and its workflow receipt in one transaction.
use crate::store::sandbox_credit_admission_rules::access_revival_needs_credit;
use crate::store::agents::read_agent;
use crate::store::mongo_read_telemetry::Read;
use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
#[cfg(test)]
use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{SandboxMaintenanceOutcome, SandboxStoreError};
use layer2_core::sandbox::{SandboxReviveCause, SandboxStatus};
use mongodb::bson::{doc, Bson, DateTime, Timestamp};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::super::agent_access_requests::{
    self as access, AgentAccessDecision, AgentAccessLease, AgentAccessPhase, AgentAccessRecord,
};
use super::super::sandbox_events::{event_id, read_event, validate_in_transaction};
use super::super::sandbox_mongo::{
    commit_transaction, is_transient, signed, start_transaction, unsigned, wait_for_reconciliation,
    CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use super::super::sandboxes::read_sandbox;
use super::evidence::fence_live_agents;
#[cfg(test)]
use super::evidence::live_activities;
use super::transaction::{ApplyError, MaintenanceReceipt};
#[cfg(test)]
use layer2_core::sandbox::store::{apply_consented_quiet_pause, SandboxMaintenanceApplication};

struct Receipt {
    maintenance: MaintenanceReceipt,
    access: AgentAccessRecord,
}
#[derive(Debug)]
enum Error {
    Access(AgentAccessError),
    Maintenance(ApplyError),
}
impl From<AgentAccessError> for Error {
    fn from(error: AgentAccessError) -> Self {
        Self::Access(error)
    }
}
impl From<ApplyError> for Error {
    fn from(error: ApplyError) -> Self {
        Self::Maintenance(error)
    }
}
impl Error {
    fn transient(&self) -> bool {
        matches!(self, Self::Maintenance(ApplyError::Driver(error)) if is_transient(error))
    }
    fn public(self) -> AgentAccessError {
        match self {
            Self::Access(error) => error,
            Self::Maintenance(ApplyError::Domain(SandboxStoreError::NotFound)) => {
                AgentAccessError::NotFound
            }
            Self::Maintenance(ApplyError::Domain(
                SandboxStoreError::Conflict | SandboxStoreError::SequenceConflict,
            )) => AgentAccessError::Conflict,
            _ => AgentAccessError::Unavailable,
        }
    }
}
fn driver(error: mongodb::error::Error) -> Error {
    ApplyError::Driver(error).into()
}
fn domain(error: SandboxStoreError) -> Error {
    ApplyError::Domain(error).into()
}

#[derive(Clone, Copy)]
enum Action {
    #[cfg(test)]
    Pause,
    Revive,
}

impl MongoSandboxStore {
    /// Revival is admitted only for the exact completed pause of this request.
    pub(crate) async fn schedule_access_request_revival(
        &self,
        lease: &AgentAccessLease,
    ) -> Result<SandboxMaintenanceOutcome, AgentAccessError> {
        self.schedule_access_lifecycle(lease, Action::Revive).await
    }

    async fn schedule_access_lifecycle(
        &self,
        lease: &AgentAccessLease,
        action: Action,
    ) -> Result<SandboxMaintenanceOutcome, AgentAccessError> {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let credit = match action {
                #[cfg(test)]
                Action::Pause => None,
                Action::Revive => access_revival_credit_preflight(self, lease).await,
            };
            let mut session = match self.client.start_session().await {
                Ok(session) => session,
                Err(error) if is_transient(&error) => continue,
                Err(_) => return Err(AgentAccessError::Unavailable),
            };
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) {
                    continue;
                }
                return Err(AgentAccessError::Unavailable);
            }
            let receipt = match apply(self, lease, action, credit.as_ref(), &mut session).await {
                Ok(receipt) => receipt,
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    if error.transient() {
                        continue;
                    }
                    return Err(error.public());
                }
            };
            if receipt.maintenance.event.is_none() {
                let _ = session.abort_guarded().await;
                return Ok(receipt.maintenance.outcome);
            }
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(receipt.maintenance.outcome),
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Failed(_) => return Err(AgentAccessError::Unavailable),
                CommitOutcome::Unknown(_) => {
                    let snapshot_time = session
                        .operation_time()
                        .ok_or(AgentAccessError::Unavailable)?;
                    let store = self.clone();
                    return wait_for_reconciliation(
                        "consented Sandbox lifecycle commit",
                        async move {
                            if reconcile(&store, &receipt, snapshot_time).await? {
                                Ok(receipt.maintenance.outcome)
                            } else {
                                Err(AgentAccessError::Unavailable)
                            }
                        },
                    )
                    .await
                    .map_err(|_| AgentAccessError::Unavailable)?;
                }
            }
        }
        Err(AgentAccessError::Unavailable)
    }
}

// formal: blocked — Refresh the stored requester standing only for an unrecorded revival under a live lease. | MongoDB and record decoding | Use the exact durable lease filter and apply access_revival_needs_credit to the decoded phase and operation. | consented_revival_requires_fresh_standing_and_replays_exact_operation
async fn access_revival_credit_preflight(
    store: &MongoSandboxStore,
    lease: &AgentAccessLease,
) -> Option<CreditPreflight> {
    store.credit_standing()?;
    let row = store
        .agent_access_requests
        .find_one(access::lease_filter(
            lease,
            DateTime::now().timestamp_millis(),
        ))
        .await
        .ok()??;
    let record = access::read(&row).ok()?;
    if !access_revival_needs_credit(record.phase, record.progress.revive_operation_id.as_deref()) {
        return None;
    }
    store
        .fresh_runtime_credit(&record.requester.owner)
        .await
        .ok()
        .flatten()
}

async fn apply(
    store: &MongoSandboxStore,
    lease: &AgentAccessLease,
    action: Action,
    credit: Option<&CreditPreflight>,
    session: &mut ClientSession,
) -> Result<Receipt, Error> {
    let document = store
        .agent_access_requests
        .find_one(access::lease_filter(
            lease,
            DateTime::now().timestamp_millis(),
        ))
        .session(&mut *session)
        .await
        .map_err(driver)?
        .ok_or(AgentAccessError::Conflict)?;
    let mut record = access::read(&document)?;
    if !matches!(record.decision, Some(AgentAccessDecision::Approved { .. }))
        || record.approved_at.is_none()
        || !match action {
            #[cfg(test)]
            Action::Pause => matches!(
                record.phase,
                AgentAccessPhase::WaitingQuiet | AgentAccessPhase::Pausing
            ),
            Action::Revive => record.phase == AgentAccessPhase::Reviving,
        }
    {
        return Err(AgentAccessError::Conflict.into());
    }
    let lineage = access::validate_lineage_transaction(store, &record.requester, session, false)
        .await
        .map_err(|error| match error {
            access::Error::Domain(error) => Error::Access(error),
            access::Error::Driver(error) | access::Error::Discovery(error) => driver(error),
            access::Error::DiscoveryStopped => Error::Access(AgentAccessError::Unavailable),
        })?;
    let mut sandboxes = store
        .sandboxes
        .aggregate([
            doc! { "$match": { "_id": record.requester.sandbox_id.as_str() } },
            doc! { "$set": { "admission_clock": "$$NOW" } },
        ])
        .session(&mut *session)
        .await
        .map_err(driver)?;
    let document = sandboxes
        .next(session)
        .await
        .transpose()
        .map_err(driver)?
        .ok_or(AgentAccessError::NotFound)?;
    let current = read_sandbox(&document).map_err(domain)?;
    let complete = |access: AgentAccessRecord, outcome| Receipt {
        maintenance: MaintenanceReceipt {
            sandbox: current.clone(),
            event: None,
            outcome,
            refusal: None,
            next_legacy_proof: None,
        },
        access,
    };
    let (op_kind, active_status, settled_status, key_scope, recorded_operation) = match action {
        #[cfg(test)]
        Action::Pause => (
            MajorOpKind::PauseSandbox,
            SandboxStatus::Pausing,
            SandboxStatus::Paused,
            "consented-pause",
            if record.phase == AgentAccessPhase::Pausing {
                Some(
                    record
                        .progress
                        .pause_operation_id
                        .as_deref()
                        .ok_or(AgentAccessError::Unavailable)?,
                )
            } else {
                None
            },
        ),
        Action::Revive => (
            MajorOpKind::ReviveSandbox,
            SandboxStatus::Reviving,
            SandboxStatus::Active,
            "consented-revive",
            record.progress.revive_operation_id.as_deref(),
        ),
    };
    if let Some(operation) = recorded_operation {
        let matching = current.operation_lease().is_some_and(|active| {
            active.op_id == operation
                && active.op_kind == op_kind
                && active.phase == OpExecPhase::Executing
                && (current.status == active_status || current.status == settled_status)
        });
        if !matching {
            return Err(AgentAccessError::Conflict.into());
        }
        return Ok(complete(
            record,
            SandboxMaintenanceOutcome::AlreadyScheduled,
        ));
    }
    let last_seq = document
        .get_i64("last_seq")
        .map_err(|_| AgentAccessError::Unavailable)
        .and_then(|value| {
            unsigned(value, "consented pause event sequence")
                .map_err(|_| AgentAccessError::Unavailable)
        })?;
    let agents = store
        .core()
        .load_sandbox_agents(&current.id, session, Read::find, read_agent)
        .await
        .map_err(ApplyError::from)?;
    let requested_at = layer2_core::now_rfc3339();
    let bucket = layer2_core::sandbox_shard_id(current.id.as_str());
    let member = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| view.owner_of(bucket).map(|owner| owner.instance_id.clone()))
        .ok_or(AgentAccessError::Unavailable)?;
    let owner_epoch = match document.get("owner_epoch") {
        Some(Bson::Int32(epoch)) if *epoch > 0 => *epoch as u64,
        Some(Bson::Int64(epoch)) if *epoch > 0 => *epoch as u64,
        None | Some(Bson::Null) => 0,
        _ => return Err(AgentAccessError::Conflict.into()),
    };
    let operation_id = layer2_core::DeterministicKeyTree::ingress_scope_key(
        current.owner.as_str(),
        key_scope,
        &record.id,
    );
    match action {
        #[cfg(test)]
        Action::Pause => {
            let approved = record.approved_services()?;
            if current
                .credential
                .effective_reaches()
                .iter()
                .any(|service| !approved.contains(service))
            {
                return Err(AgentAccessError::Invalid.into());
            }
            let activities = live_activities(store, &agents, session, &requested_at).await?;
            let result = apply_consented_quiet_pause(
                &current,
                &activities,
                &record.requester.owner,
                &requested_at,
                || {
                    let now = document
                        .get_datetime("admission_clock")
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                        .timestamp_millis();
                    layer2_core::sandbox::lifecycle::ActiveOpLease::successor(
                        current.operation_lease(),
                        operation_id.clone(),
                        MajorOpKind::PauseSandbox,
                        member.clone(),
                        now,
                    )
                    .ok_or(SandboxStoreError::Conflict)
                },
            )
            .map_err(domain)?;
            if let SandboxMaintenanceApplication::Complete(outcome) = result {
                return Ok(complete(record, outcome));
            }
        }
        Action::Revive => {
            let pause = record
                .progress
                .pause_operation_id
                .as_deref()
                .ok_or(AgentAccessError::Unavailable)?;
            let settled_pause = current.operation_lease().is_some_and(|active| {
                active.op_id == pause
                    && active.op_kind == MajorOpKind::PauseSandbox
                    && active.phase == OpExecPhase::Executing
            });
            if current.status != SandboxStatus::Paused
                || !settled_pause
                || current.lifecycle.checkpoint_capture.is_some()
                || current.runtime.is_some()
                || current.in_flight_operation().is_some()
                || current.work.lease.is_some()
                || current.credential.pending.is_some()
                || !record
                    .approved_services()?
                    .iter()
                    .all(|service| current.credential.effective_reaches().contains(service))
            {
                return Err(AgentAccessError::Conflict.into());
            }
            store
                .check_fresh_runtime_credit(session, &current, credit)
                .await
                .map_err(driver)?
                .map_err(domain)?;
        }
    }
    validate_in_transaction(store, &current.id, last_seq, session)
        .await
        .map_err(ApplyError::from)?;
    super::super::resource_access::fence_lineage(store, &lineage.resource, session)
        .await
        .map_err(|error| match error {
            super::super::resource_access::ReadError::Driver(error) => driver(error),
            _ => AgentAccessError::Conflict.into(),
        })?;
    fence_live_agents(store, &agents, session).await?;
    let (sandbox, admitted) = match action {
        #[cfg(test)]
        Action::Pause => {
            let owner_epoch = match owner_epoch {
                0 if current.operation_lease().is_none() => 1,
                0 => return Err(AgentAccessError::Conflict.into()),
                epoch => epoch,
            };
            store
                .stage_retained_pause(
                    session,
                    &current,
                    RetainedPause {
                        operation_id: &operation_id,
                        owner_member: &member,
                        owner_epoch,
                        at: &requested_at,
                        cause: RetainedPauseCause::Manual,
                        notice: Some("Applying your approved service access update.".into()),
                    },
                )
                .await
        }
        Action::Revive => {
            store
                .admit_same_image_revive(
                    session,
                    &current,
                    SameImageRevive {
                        operation_id: &operation_id,
                        owner_member: &member,
                        owner_epoch,
                        cause: SandboxReviveCause::ExplicitRequest,
                        at: &requested_at,
                        pending_followup_update: None,
                    },
                )
                .await
        }
    }
    .map_err(|error| match error {
        crate::store::sandbox_transactions::ApplyError::Domain(error) => domain(error),
        crate::store::sandbox_transactions::ApplyError::Driver(error) => driver(error),
    })?;
    let event_seq = last_seq.checked_add(1).ok_or(AgentAccessError::Conflict)?;
    let event_row = store
        .sandbox_events
        .find_one(doc! { "_id": event_id(&current.id, event_seq) })
        .session(&mut *session)
        .await
        .map_err(driver)?
        .ok_or(AgentAccessError::Conflict)?;
    let event = read_event(&event_row).map_err(domain)?;
    if event.appended_at != sandbox.updated_at
        || event.kind
            != (layer2_core::sandbox::SandboxEventKind::StatusChanged {
                from: current.status,
                to: sandbox.status,
            })
    {
        return Err(AgentAccessError::Conflict.into());
    }
    let mut predicate = access::lease_filter(lease, DateTime::now().timestamp_millis());
    predicate.insert(
        "record.revision",
        signed(record.revision, "access request revision")
            .map_err(|_| AgentAccessError::Conflict)?,
    );
    record.revision = record
        .revision
        .checked_add(1)
        .filter(|revision| *revision <= i64::MAX as u64)
        .ok_or(AgentAccessError::Unavailable)?;
    record.phase = match action {
        #[cfg(test)]
        Action::Pause => AgentAccessPhase::Pausing,
        Action::Revive => AgentAccessPhase::Reviving,
    };
    record.updated_at = requested_at;
    let operation_id = Some(admitted.op_id);
    match action {
        #[cfg(test)]
        Action::Pause => record.progress.pause_operation_id = operation_id,
        Action::Revive => record.progress.revive_operation_id = operation_id,
    }
    let advanced = store
        .agent_access_requests
        .replace_one(predicate, access::document(&record)?)
        .session(&mut *session)
        .await
        .map_err(driver)?;
    if advanced.matched_count != 1 {
        return Err(AgentAccessError::Conflict.into());
    }
    Ok(Receipt {
        maintenance: MaintenanceReceipt {
            sandbox,
            event: Some(event),
            outcome: SandboxMaintenanceOutcome::Scheduled,
            refusal: None,
            next_legacy_proof: None,
        },
        access: record,
    })
}

async fn reconcile(
    store: &MongoSandboxStore,
    receipt: &Receipt,
    time: Timestamp,
) -> Result<bool, AgentAccessError> {
    if !super::reconcile(store, &receipt.maintenance, time)
        .await
        .map_err(|_| AgentAccessError::Unavailable)?
    {
        return Ok(false);
    }
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(|_| AgentAccessError::Unavailable)?;
    let actual = store
        .agent_access_requests
        .find_one(doc! { "_id": &receipt.access.id })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|_| AgentAccessError::Unavailable)?;
    Ok(actual.as_ref().map(access::read).transpose()?.as_ref() == Some(&receipt.access))
}

#[cfg(test)]
#[path = "consented_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "consented_revival_tests.rs"]
mod revival_tests;

#[cfg(test)]
#[path = "consented_scope_tests.rs"]
mod scope_tests;
