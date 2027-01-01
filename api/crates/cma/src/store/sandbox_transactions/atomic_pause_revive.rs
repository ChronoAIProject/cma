//! Admission for numbered lifecycle operations on a retained Sandbox home.

use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::read_sandbox;
use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::retained_provider_readback::revive_dispatch::revive_dispatch_from_row;
use cma_core_store::retained_provider_readback::revive_readback::{
    RetainedReviveInputs, RetainedReviveRecords,
};
pub(crate) use cma_core_store::retained_provider_readback::ReviveBatchDispatch;
use cma_core_store::retained_provider_readback::ReviveCredentialRenewal;
use cma_core_store::sandbox_transactions::revive_command_settlement::{
    PublishedRevive, RevivedCommandWrites,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::CommandFailure;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, SandboxReviveCause};
use layer2_core::AgentId;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use layer3_adapter::{RuntimeHandle, RuntimeStatus, RuntimeTransitionPermit};
use mongodb::bson::{self, Bson, Document};
use mongodb::ClientSession;

#[path = "atomic_pause_revive/admission.rs"]
mod admission;
#[path = "atomic_pause_revive/agents.rs"]
mod agents;
#[path = "atomic_pause_revive/command.rs"]
mod command;
#[path = "atomic_pause_revive/credit.rs"]
mod credit;
#[cfg(test)]
#[path = "atomic_pause_revive/credit_tests.rs"]
mod credit_tests;
#[cfg(test)]
#[path = "atomic_pause_revive/dispatch_tests.rs"]
mod dispatch;
#[path = "atomic_pause_revive/pause.rs"]
mod pause;
#[path = "atomic_pause_revive/revive.rs"]
mod revive;
#[path = "atomic_pause_revive/rollback.rs"]
mod rollback;

pub(in crate::store) use command::retained_command_epoch;
pub(in crate::store) use revive::retained_revive_fields;

pub(in crate::store) const RETAINED_OPERATION_RESET_FIELDS: &[&str] = &[
    "op_retry_at_ms",
    "op_rollback_cause",
    "op_committed_phase",
    crate::store::agent_commands::binding::REVIVE_TRIGGER_COMMAND,
    "op_revive_dispatch",
    "op_revive_receipt_sha256",
    "op_revive_receiver_predecessor",
    "op_revive_rollback_sha256",
    "op_revive_rollback_suspend_permit",
    "op_runtime_transition_permit",
    "op_pause_receipt_sha256",
];

/// A caller that admits a Paused image update supplies its authorized target,
/// as well as the operation identity its request receipt will retain.
pub(in crate::store) struct SameImageRevive<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub cause: SandboxReviveCause,
    pub at: &'a str,
    pub pending_followup_update: Option<&'a str>,
}

pub(in crate::store) struct RetainedPause<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub at: &'a str,
    pub cause: RetainedPauseCause<'a>,
    pub notice: Option<String>,
}

pub(in crate::store) enum RetainedPauseCause<'a> {
    Manual,
    PrepaidFunding,
    Inactivity { eligible_at: &'a str },
    SpendStop,
    CreditStop(credit::GuardedCreditPause<'a>),
}

fn capture_revive_credential_renewal(
    sandbox: &Sandbox,
    deadline_at_ms: i64,
) -> Result<Option<ReviveCredentialRenewal>, ApplyError> {
    let credential = &sandbox.credential;
    if !credential.source.is_managed() {
        return Ok(None);
    }
    let deadline = u64::try_from(deadline_at_ms.div_euclid(1_000)).map_err(|_| conflict())?;
    let current_is_usable = credential
        .current
        .as_ref()
        .and_then(|current| layer2_core::seconds_from_rfc3339(&current.expires_at))
        .is_some_and(|expires_at| expires_at > deadline);
    if current_is_usable && !sandbox.needs_service_access_credential() {
        return Ok(None);
    }
    ReviveCredentialRenewal::for_next_generation(sandbox)
        .map(Some)
        .map_err(ApplyError::Domain)
}

impl RetainedReviveRecords for MongoSandboxStore {
    fn decode_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError> {
        read_sandbox(row)
    }

    fn decode_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError> {
        crate::store::agents::read_agent(row)
    }

    fn pending_deletions<'a>(
        &'a self,
        session: &'a mut ClientSession,
        sandbox: &'a Sandbox,
        op_fence: u64,
    ) -> BoxFuture<'a, Result<Vec<RetainedDirectoryTombstone>, ApplyError>> {
        Box::pin(self.read_retained_reopen_tombstones(session, sandbox, op_fence))
    }
}

/// Supply this store's decoders to the retained reads in Core Store.
impl MongoSandboxStore {
    pub(crate) async fn read_revive_unlaunched_source(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.core().read_revive_unlaunched_source(self, ctx).await
    }

    pub(crate) async fn read_retained_revive_inputs(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RetainedReviveInputs>, SandboxStoreError> {
        self.core().read_retained_revive_inputs(self, ctx).await
    }

    pub(crate) async fn read_revive_receiver_dispatch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ReviveBatchDispatch>, SandboxStoreError> {
        self.core().read_revive_receiver_dispatch(self, ctx).await
    }

    pub(crate) fn revive_dispatch_from_row(
        ctx: &OperationContext,
        row: &Document,
    ) -> Result<Option<ReviveBatchDispatch>, SandboxStoreError> {
        revive_dispatch_from_row(ctx, row, read_sandbox)
    }

    /// Bind the batch before the worker sends it. A lost response repeats the
    /// same durable dispatch.
    pub(crate) async fn confirm_revive_batch_dispatch(
        &self,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        observed: &RuntimeStatus,
        payload_sha256: &str,
        tombstones: &[RetainedDirectoryTombstone],
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let dispatch = ReviveBatchDispatch {
            runtime_id: runtime.0.clone(),
            boot_id: observed.boot_id.clone(),
            home_identity: observed.home_identity.clone(),
            payload_sha256: payload_sha256.to_owned(),
            tombstones: tombstones.to_vec(),
        };
        self.core()
            .confirm_revive_batch_dispatch(self, ctx, sandbox, observed, &dispatch)
            .await
    }

    pub(crate) async fn read_revive_resume_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        self.core().read_revive_resume_replay(self, ctx).await
    }

    pub(crate) async fn read_pause_suspend_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        self.core().read_pause_suspend_replay(self, ctx).await
    }

    pub(crate) async fn retained_transition_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.core()
            .retained_transition_permit(self, ctx, expected, proposed)
            .await
    }

    pub(crate) async fn retained_revive_rollback_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.core()
            .retained_revive_rollback_permit(self, ctx, expected, proposed)
            .await
    }

    async fn read_paused_revive_agents(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Vec<Agent>, ApplyError> {
        self.core()
            .read_paused_revive_agents(self, sandbox, session)
            .await
    }
}

pub(crate) struct CurrentRevivePublication {
    pub(crate) lease: ActiveOpLease,
    pub(crate) sandbox: Sandbox,
    pub(crate) agents: Vec<layer2_core::sandbox::Agent>,
    pub(crate) runtime: layer3_adapter::RuntimeHandle,
    pub(crate) receiver: layer3_adapter::wire::v4::RuntimeIdentity,
    pub(crate) credential_renewal: Option<u64>,
}

pub(in crate::store) use cma_core_store::retained_revive_agents::RetainedAgentPublication;

// The previous Paused parent identifies the operation that parked its child.
// Capture this before replacing the parent's lease with Op 7. When retrying
// Revive after a rolled-back Revive, keep and revalidate the original parking
// operation (PauseSandbox / UpdateSandboxImage) so paused children and
// owner-stopped closure proofs still match on retry.
fn revive_predecessor(
    row: &Document,
    source: &Sandbox,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    let predecessor = source.operation_lease().filter(|previous| {
        source.status == SandboxStatus::Paused
            && matches!(
                previous.op_kind,
                MajorOpKind::PauseSandbox
                    | MajorOpKind::ReviveSandbox
                    | MajorOpKind::UpdateSandboxImage
            )
    });
    match predecessor {
        Some(previous)
            if previous.op_kind == MajorOpKind::ReviveSandbox
                && previous.phase == OpExecPhase::FencingRollback =>
        {
            let value = match row.get("op_revive_predecessor_operation") {
                Some(Bson::Null) => return Ok(None),
                Some(value) => value,
                None => return Err(conflict()),
            };
            let prior: ActiveOpLease = bson::deserialize_from_bson(value.clone())
                .map_err(|error| corrupt(error.to_string()))?;
            if !matches!(
                prior.op_kind,
                MajorOpKind::PauseSandbox | MajorOpKind::UpdateSandboxImage
            ) || prior.op_fence >= previous.originating_fence()
            {
                return Err(conflict());
            }
            Ok(Some(prior))
        }
        other => Ok(other.cloned()),
    }
}

impl RevivedCommandWrites for MongoSandboxStore {
    fn settle_trigger<'a>(
        &'a self,
        session: &'a mut ClientSession,
        revive: PublishedRevive<'a>,
        parent: &'a Document,
        published_at: &'a str,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        use crate::store::agent_commands::binding::ReviveTriggerOutcome;
        Box::pin(async move {
            self.settle_revive_trigger(
                session,
                command_revive(revive),
                parent,
                ReviveTriggerOutcome::Published(published_at),
            )
            .await
            .map_err(command_apply_error)
        })
    }

    fn settle_agent<'a>(
        &'a self,
        session: &'a mut ClientSession,
        revive: PublishedRevive<'a>,
        agent: &'a AgentId,
        failure: Option<CommandFailure>,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        use crate::store::agent_commands::binding::ReviveSettlement;
        let outcome = failure.map_or(ReviveSettlement::Runnable, ReviveSettlement::Failed);
        Box::pin(async move {
            self.settle_revive(
                session,
                command_revive(revive),
                agent,
                SandboxStatus::Active,
                outcome,
            )
            .await
            .map(|_| ())
            .map_err(command_apply_error)
        })
    }
}

fn command_revive(
    revive: PublishedRevive<'_>,
) -> crate::store::agent_commands::binding::CommandReviveOperation<'_> {
    crate::store::agent_commands::binding::CommandReviveOperation {
        sandbox_id: revive.sandbox_id,
        op_id: revive.op_id,
        op_fence: revive.op_fence,
    }
}

fn command_apply_error(error: crate::store::agent_commands::ApplyError) -> ApplyError {
    match error {
        crate::store::agent_commands::ApplyError::Domain(error) => {
            ApplyError::Domain(crate::store::agent_commands::binding::domain_error(error))
        }
        crate::store::agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}

pub(super) fn numeric_matches(value: &Bson, expected: i64) -> bool {
    match value {
        Bson::Int32(value) => i64::from(*value) == expected,
        Bson::Int64(value) => *value == expected,
        _ => false,
    }
}

fn retained_publication_filter(
    ctx: &OperationContext,
    status: SandboxStatus,
    receipt: Document,
) -> Result<Document, SandboxStoreError> {
    let mut filter = crate::store::work_schema::sandbox_phase_filter(
        status.as_str(),
        ctx,
        OpExecPhase::Executing,
        false,
    )?;
    filter.extend(receipt);
    Ok(filter)
}

fn db_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn domain_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => db_unavailable(error),
    }
}

pub(super) fn guarded_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => corrupt(message),
    }
}

pub(super) fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

pub(super) fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}
