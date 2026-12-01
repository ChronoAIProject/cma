//! Admit owner-approved quiescence and its workflow receipt in one transaction.
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{SandboxMaintenanceOutcome, SandboxStoreError};
use layer2_core::sandbox::{
    Sandbox, SandboxEvent, SandboxEventKind, SandboxReviveCause, SandboxStatus,
};
use layer2_core::{DeterministicKeyTree, SandboxId};
use mongodb::bson::{doc, Bson, DateTime, Timestamp};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::super::agent_access_requests::{
    self as access, AgentAccessDecision, AgentAccessLease, AgentAccessPhase, AgentAccessRecord,
};
use super::super::lifecycle_execution::load_sandbox_agents;
use super::super::sandbox_controls::atomic_pause_revive::SameImageRevive;
use super::super::sandbox_events::validate_in_transaction;
use super::super::sandbox_mongo::{
    commit_transaction, is_transient, signed, start_transaction, unsigned, wait_for_reconciliation,
    CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use super::super::sandboxes::read_sandbox;
use super::evidence::fence_live_agents;
use super::transaction::{ApplyError, MaintenanceReceipt};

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
enum Action<'a> {
    #[cfg(test)]
    Pause,
    Revive {
        routed_id: &'a SandboxId,
        owner_member: &'a str,
        owner_epoch: u64,
    },
}

impl Action<'_> {
    fn operation(self) -> (MajorOpKind, SandboxStatus, SandboxStatus) {
        match self {
            #[cfg(test)]
            Self::Pause => (
                MajorOpKind::PauseSandbox,
                SandboxStatus::Pausing,
                SandboxStatus::Paused,
            ),
            Self::Revive { .. } => (
                MajorOpKind::ReviveSandbox,
                SandboxStatus::Reviving,
                SandboxStatus::Active,
            ),
        }
    }

    fn operation_id(self, record: &AgentAccessRecord) -> Option<String> {
        match self {
            #[cfg(test)]
            Self::Pause => record.progress.pause_operation_id.clone(),
            Self::Revive { .. } => record.progress.revive_operation_id.clone(),
        }
    }
}

impl MongoSandboxStore {
    /// The routed member and epoch are receiver custody for this Sandbox.
    /// Admission and replay return the exact operation recorded in consent progress.
    pub(crate) async fn schedule_access_request_revival(
        &self,
        lease: &AgentAccessLease,
        routed_id: &SandboxId,
        owner_member: &str,
        owner_epoch: u64,
    ) -> Result<(SandboxMaintenanceOutcome, Option<String>), AgentAccessError> {
        self.schedule_access_lifecycle(
            lease,
            Action::Revive {
                routed_id,
                owner_member,
                owner_epoch,
            },
        )
        .await
    }

    async fn schedule_access_lifecycle(
        &self,
        lease: &AgentAccessLease,
        action: Action<'_>,
    ) -> Result<(SandboxMaintenanceOutcome, Option<String>), AgentAccessError> {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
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
            let receipt = match apply(self, lease, action, &mut session).await {
                Ok(receipt) => receipt,
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    if error.transient() {
                        continue;
                    }
                    return Err(error.public());
                }
            };
            let result = (
                receipt.maintenance.outcome,
                action.operation_id(&receipt.access),
            );
            if receipt.maintenance.event.is_none() {
                let _ = session.abort_guarded().await;
                return Ok(result);
            }
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    self.sandbox_admitted.notify_one();
                    return Ok(result);
                }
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
                                store.sandbox_admitted.notify_one();
                                Ok(result)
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

async fn apply(
    store: &MongoSandboxStore,
    lease: &AgentAccessLease,
    action: Action<'_>,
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
            Action::Revive { .. } => record.phase == AgentAccessPhase::Reviving,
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
    let document = store
        .sandboxes
        .find_one(doc! { "_id": record.requester.sandbox_id.as_str() })
        .session(&mut *session)
        .await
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
    let recorded_operation = match action {
        #[cfg(test)]
        Action::Pause if record.phase == AgentAccessPhase::Pausing => Some(
            record
                .progress
                .pause_operation_id
                .as_deref()
                .ok_or(AgentAccessError::Unavailable)?,
        ),
        Action::Revive { .. } => record.progress.revive_operation_id.as_deref(),
        #[cfg(test)]
        Action::Pause => None,
    };
    if let Some(operation) = recorded_operation {
        let (kind, in_progress, completed) = action.operation();
        if (current.status != in_progress && current.status != completed)
            || !latest_operation_matches(&current, operation, kind)
        {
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
    let agents = load_sandbox_agents(store, &current.id, session)
        .await
        .map_err(ApplyError::from)?;
    let requested_at = layer2_core::now_rfc3339();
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
    let (sandbox, event, operation_id) = match action {
        #[cfg(test)]
        Action::Pause => match tests::stage_historical_pause(
            store,
            session,
            tests::HistoricalPause {
                current: &current,
                agents: &agents,
                record: &record,
                requested_at: &requested_at,
                last_seq,
            },
        )
        .await?
        {
            tests::HistoricalPauseOutcome::Complete(outcome) => {
                return Ok(complete(record, outcome))
            }
            tests::HistoricalPauseOutcome::Admitted(receipt) => *receipt,
        },
        Action::Revive {
            routed_id,
            owner_member,
            owner_epoch,
        } => {
            let pause = record
                .progress
                .pause_operation_id
                .as_deref()
                .ok_or(AgentAccessError::Unavailable)?;
            if routed_id != &current.id
                || owner_member.is_empty()
                || !matches_epoch(&document, owner_epoch)
                || current.status != SandboxStatus::Paused
                || !latest_operation_matches(&current, pause, MajorOpKind::PauseSandbox)
                || current.lifecycle.checkpoint_capture.is_some()
                || current.runtime.is_some()
                || current.credential.pending.is_some()
                || !record
                    .approved_services()?
                    .iter()
                    .all(|service| current.credential.effective_reaches().contains(service))
            {
                return Err(AgentAccessError::Conflict.into());
            }
            let predecessor = current
                .operation_lease()
                .ok_or(AgentAccessError::Conflict)?;
            let operation_id = DeterministicKeyTree::new(
                current.id.as_str(),
                &record.id,
                predecessor.originating_fence(),
            )
            .supervisor_operation_key("access_request_revive");
            let (sandbox, admitted) = store
                .admit_same_image_revive(
                    session,
                    &current,
                    SameImageRevive {
                        operation_id: operation_id.as_str(),
                        owner_member,
                        owner_epoch,
                        cause: SandboxReviveCause::ExplicitRequest,
                        at: &requested_at,
                        pending_followup_update: None,
                    },
                )
                .await
                .map_err(retained_error)?;
            let event = SandboxEvent {
                sandbox_id: sandbox.id.clone(),
                seq: last_seq.checked_add(1).ok_or(AgentAccessError::Conflict)?,
                appended_at: sandbox.updated_at.clone(),
                kind: SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Paused,
                    to: SandboxStatus::Reviving,
                },
            };
            (sandbox, event, admitted.op_id)
        }
    };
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
        Action::Revive { .. } => AgentAccessPhase::Reviving,
    };
    record.updated_at = requested_at;
    let operation_id = Some(operation_id);
    match action {
        #[cfg(test)]
        Action::Pause => record.progress.pause_operation_id = operation_id,
        Action::Revive { .. } => record.progress.revive_operation_id = operation_id,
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

fn retained_error(error: crate::store::sandbox_transactions::ApplyError) -> Error {
    match error {
        crate::store::sandbox_transactions::ApplyError::Domain(error) => domain(error),
        crate::store::sandbox_transactions::ApplyError::Driver(error) => driver(error),
    }
}

fn matches_epoch(row: &mongodb::bson::Document, epoch: u64) -> bool {
    let Ok(epoch) = signed(epoch, "consented receiver epoch") else {
        return false;
    };
    epoch > 0
        && match row.get("owner_epoch") {
            Some(Bson::Int64(stored)) => *stored == epoch,
            Some(Bson::Int32(stored)) => i64::from(*stored) == epoch,
            _ => false,
        }
}

fn latest_operation_matches(sandbox: &Sandbox, expected: &str, kind: MajorOpKind) -> bool {
    sandbox
        .operation_lease()
        .is_some_and(|lease| lease.op_id == expected && lease.op_kind == kind)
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
