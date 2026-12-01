//! Admit owner-approved quiescence and its workflow receipt in one transaction.
use crate::store::{
    agent_log_integrity::IntegrityFailurePolicy,
    agent_log_segments::transaction_scope::TransactionScope,
    transaction_terminal::GuardedTerminal as _,
};
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{
    apply_consented_quiet_pause, SandboxMaintenanceApplication, SandboxMaintenanceOutcome,
    SandboxStoreError,
};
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
use super::super::sandbox_controls::atomic_pause_revive::{
    RetainedPause, RetainedPauseCause, SameImageRevive,
};
use super::super::sandbox_events::validate_in_transaction;
use super::super::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_transient, signed, unsigned,
    wait_for_reconciliation, CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use super::super::sandboxes::read_sandbox;
use super::evidence::{
    fence_live_agents, live_activities_with_sources, scoped::CapturedActivities, LogValidation,
};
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
        matches!(self, Self::Maintenance(ApplyError::Driver(error)) if is_confirmed_body_retry(error))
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

impl From<access::Error> for Error {
    fn from(error: access::Error) -> Self {
        match error {
            access::Error::Domain(error) => error.into(),
            access::Error::Driver(error) | access::Error::Discovery(error) => driver(error),
            access::Error::DiscoveryStopped => AgentAccessError::Unavailable.into(),
        }
    }
}

pub(in crate::store) struct PausePreflight<'a> {
    store: &'a MongoSandboxStore,
    record: &'a AgentAccessRecord,
    parent: &'a Sandbox,
    at: &'a str,
    sources: CapturedActivities,
}

impl PausePreflight<'_> {
    pub(in crate::store) async fn verify(
        &self,
        session: &mut ClientSession,
    ) -> Result<bool, access::Error> {
        let Self {
            store,
            record,
            parent,
            at,
            sources,
        } = self;
        if parent.status != SandboxStatus::Active {
            return Ok(false);
        }
        let approved = record.approved_services()?;
        if parent
            .credential
            .effective_reaches()
            .iter()
            .any(|service| !approved.contains(service))
        {
            return Err(AgentAccessError::Invalid.into());
        }
        let requester =
            access::validate_lineage_transaction(store, &record.requester, session, true).await?;
        if requester.resource.lineage.sandbox != **parent {
            return Err(AgentAccessError::Conflict.into());
        }
        super::super::resource_access::fence_lineage(store, &requester.resource, session)
            .await
            .map_err(|error| match error {
                super::super::resource_access::ReadError::Driver(error) => {
                    access::Error::Driver(error)
                }
                _ => access::Error::Domain(AgentAccessError::Conflict),
            })?;
        let agents = load_sandbox_agents(store, &parent.id, session)
            .await
            .map_err(ApplyError::from)
            .map_err(pause_evidence_error)?;
        fence_live_agents(store, &agents, session)
            .await
            .map_err(pause_evidence_error)?;
        let activities = live_activities_with_sources(
            store,
            &agents,
            session,
            at,
            Some(sources),
            LogValidation {
                failure_policy: IntegrityFailurePolicy::Quarantine,
                certified_legacy: None,
                legacy_formats_checked: false,
                use_recovery_activity: true,
            },
            false,
        )
        .await
        .map_err(pause_evidence_error)?;
        if activities
            .iter()
            .any(|activity| activity.external_activity_present)
        {
            return Ok(false);
        }
        let application =
            apply_consented_quiet_pause(parent, &activities, &record.requester.owner, at)
                .map_err(ApplyError::Domain)
                .map_err(pause_evidence_error)?;
        match application {
            SandboxMaintenanceApplication::Persist { sandbox, .. } => Ok(!store
                .legacy_reuse_blocks_quiescence(parent, &sandbox, session)
                .await?),
            SandboxMaintenanceApplication::Complete(_) => Ok(false),
        }
    }
}

fn pause_evidence_error(error: ApplyError) -> access::Error {
    match error {
        ApplyError::Driver(error) => error.into(),
        error => Error::from(error).public().into(),
    }
}

#[derive(Clone, Copy)]
struct Route<'a> {
    id: &'a SandboxId,
    member: &'a str,
    epoch: u64,
}

#[derive(Clone, Copy)]
enum Action<'a> {
    #[cfg(test)]
    HistoricalPause,
    Pause(Route<'a>),
    Revive(Route<'a>),
}

impl Action<'_> {
    fn operation(self) -> (MajorOpKind, SandboxStatus, SandboxStatus) {
        match self {
            Self::Revive(_) => (
                MajorOpKind::ReviveSandbox,
                SandboxStatus::Reviving,
                SandboxStatus::Active,
            ),
            _ => (
                MajorOpKind::PauseSandbox,
                SandboxStatus::Pausing,
                SandboxStatus::Paused,
            ),
        }
    }

    fn operation_id(self, record: &AgentAccessRecord) -> &Option<String> {
        match self {
            Self::Revive(_) => &record.progress.revive_operation_id,
            _ => &record.progress.pause_operation_id,
        }
    }

    fn record_admission(self, record: &mut AgentAccessRecord, operation_id: String) {
        match self {
            Self::Revive(_) => {
                record.phase = AgentAccessPhase::Reviving;
                record.progress.revive_operation_id = Some(operation_id);
            }
            _ => {
                record.phase = AgentAccessPhase::Pausing;
                record.progress.pause_operation_id = Some(operation_id);
            }
        }
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn capture_consented_pause<'a>(
        &'a self,
        scope: &mut TransactionScope<'_>,
        record: &'a AgentAccessRecord,
        parent: &'a Sandbox,
        at: &'a str,
    ) -> Result<PausePreflight<'a>, access::Error> {
        let sources = CapturedActivities::capture(self, &parent.id, scope)
            .await
            .map_err(pause_evidence_error)?;
        Ok(PausePreflight {
            store: self,
            record,
            parent,
            at,
            sources,
        })
    }

    pub(crate) async fn schedule_consented_access_pause(
        &self,
        lease: &AgentAccessLease,
        routed_id: &SandboxId,
        owner_member: &str,
        owner_epoch: u64,
    ) -> Result<(SandboxMaintenanceOutcome, Option<String>), AgentAccessError> {
        self.schedule_access_lifecycle(
            lease,
            Action::Pause(Route {
                id: routed_id,
                member: owner_member,
                epoch: owner_epoch,
            }),
        )
        .await
    }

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
            Action::Revive(Route {
                id: routed_id,
                member: owner_member,
                epoch: owner_epoch,
            }),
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
            let attempt_result = match TransactionScope::start(&mut session).await {
                Ok(scope) => apply(self, lease, action, scope).await,
                Err(error) => Err(driver(error)),
            };
            let receipt = match attempt_result {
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
                action.operation_id(&receipt.access).clone(),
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
    mut scope: TransactionScope<'_>,
) -> Result<Receipt, Error> {
    let document = scope
        .find_one(
            &store.agent_access_requests,
            access::lease_filter(lease, DateTime::now().timestamp_millis()),
        )
        .await
        .map_err(driver)?
        .ok_or(AgentAccessError::Conflict)?;
    let mut record = access::read(&document)?;
    if !matches!(record.decision, Some(AgentAccessDecision::Approved { .. }))
        || record.approved_at.is_none()
        || !match action {
            Action::Revive(_) => record.phase == AgentAccessPhase::Reviving,
            _ => matches!(
                record.phase,
                AgentAccessPhase::WaitingQuiet | AgentAccessPhase::Pausing
            ),
        }
    {
        return Err(AgentAccessError::Conflict.into());
    }
    let document = scope
        .find_one(
            &store.sandboxes,
            doc! { "_id": record.requester.sandbox_id.as_str() },
        )
        .await
        .map_err(driver)?
        .ok_or(AgentAccessError::NotFound)?;
    let current = read_sandbox(&document).map_err(domain)?;
    match action {
        Action::Pause(route) | Action::Revive(route)
            if route.id != &current.id
                || route.member.is_empty()
                || !matches_epoch(&document, route.epoch) =>
        {
            return Err(AgentAccessError::Conflict.into());
        }
        _ => {}
    }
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
    let recorded_operation = action.operation_id(&record);
    if record.phase == AgentAccessPhase::Pausing && recorded_operation.is_none() {
        return Err(AgentAccessError::Unavailable.into());
    }
    if let Some(operation) = recorded_operation.as_deref() {
        access::validate_lineage_transaction(store, &record.requester, scope.release(), false)
            .await?;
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
    let requested_at = layer2_core::now_rfc3339();
    let (session, sandbox, operation_id) = match action {
        #[cfg(test)]
        Action::HistoricalPause => {
            let session = scope.release();
            let agents =
                fence_access_lifecycle(store, &record, &current, last_seq, session).await?;
            match scope_tests::stage_historical_pause(
                store,
                session,
                scope_tests::HistoricalPause {
                    current: &current,
                    agents: &agents,
                    record: &record,
                    requested_at: &requested_at,
                    last_seq,
                },
            )
            .await?
            {
                scope_tests::HistoricalPauseOutcome::Complete(outcome) => {
                    return Ok(complete(record, outcome));
                }
                scope_tests::HistoricalPauseOutcome::Admitted(receipt) => {
                    let (sandbox, _, operation_id) = *receipt;
                    (session, sandbox, operation_id)
                }
            }
        }
        Action::Pause(route) => {
            if !scope
                .verify_consented_pause(store, &record, &current, &requested_at)
                .await?
            {
                return Ok(complete(record, SandboxMaintenanceOutcome::NotEligible));
            }
            let operation_id = DeterministicKeyTree::ingress_scope_key(
                current.id.as_str(),
                "access_request_pause",
                &record.id,
            );
            let (session, sandbox, admitted) = store
                .stage_retained_pause_with_agents(
                    scope,
                    &current,
                    RetainedPause {
                        operation_id: &operation_id,
                        owner_member: route.member,
                        owner_epoch: route.epoch,
                        at: &requested_at,
                        cause: RetainedPauseCause::Manual,
                        notice: Some("Applying your approved service access update.".into()),
                    },
                )
                .await
                .map_err(retained_error)?;
            (session, sandbox, admitted.op_id)
        }
        Action::Revive(route) => {
            let session = scope.release();
            fence_access_lifecycle(store, &record, &current, last_seq, session).await?;
            let pause = record
                .progress
                .pause_operation_id
                .as_deref()
                .ok_or(AgentAccessError::Unavailable)?;
            if current.status != SandboxStatus::Paused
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
                        owner_member: route.member,
                        owner_epoch: route.epoch,
                        cause: SandboxReviveCause::ExplicitRequest,
                        at: &requested_at,
                        pending_followup_update: None,
                    },
                )
                .await
                .map_err(retained_error)?;
            (session, sandbox, admitted.op_id)
        }
    };
    let event = SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: last_seq.checked_add(1).ok_or(AgentAccessError::Conflict)?,
        appended_at: sandbox.updated_at.clone(),
        kind: SandboxEventKind::StatusChanged {
            from: current.status,
            to: sandbox.status,
        },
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
    record.updated_at = requested_at;
    action.record_admission(&mut record, operation_id);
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

async fn fence_access_lifecycle(
    store: &MongoSandboxStore,
    record: &AgentAccessRecord,
    current: &Sandbox,
    last_seq: u64,
    session: &mut ClientSession,
) -> Result<Vec<layer2_core::sandbox::Agent>, Error> {
    let lineage =
        access::validate_lineage_transaction(store, &record.requester, session, false).await?;
    validate_in_transaction(store, &current.id, last_seq, session)
        .await
        .map_err(ApplyError::from)?;
    super::super::resource_access::fence_lineage(store, &lineage.resource, session)
        .await
        .map_err(|error| match error {
            super::super::resource_access::ReadError::Driver(error) => driver(error),
            _ => AgentAccessError::Conflict.into(),
        })?;
    let agents = load_sandbox_agents(store, &current.id, session)
        .await
        .map_err(ApplyError::from)?;
    fence_live_agents(store, &agents, session).await?;
    Ok(agents)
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
