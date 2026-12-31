//! Prepare and publish the original outcome of one failed lifecycle step.
use cma_operation_runner::fenced_timeout::{
    startup_agent_slot, startup_deadline_guard, startup_purge_custody, startup_purge_reservation,
    startup_readback_confirmation, StartupDeadlineGuard,
    StartupAgentSlot, StartupLeaseTiming as StartupTiming, StartupPurgeCustody, StartupPurgeReservation,
};
use super::effects::{AgentOperationClaim, AgentPurgePlan};
use super::*;
use crate::sandbox::worker::fenced_timeout::{
    confirmed_transition, Confirmed, ExecError, OperationContext, QuiescenceAuthority,
    QuiescenceEvidence,
    QuiescenceProof, RollbackCause, TimeoutPersistence,
};
use crate::store::agent_ownership::MongoAgentOwnership;
use crate::store::startup_open::{
    StartupRollbackProof, StartupSkillFailure, StartupWorktreeRefusal, RECORD_SKILLS,
    SKILL_FAILURE, WORKTREE_REFUSAL,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use cma_am_mongo_primitives::transactions::{CommitFailure, CommitOperation, CommitResolution};
use cma_operation_runner::fenced_timeout::reply_acknowledges_request_fence;
use cma_operation_runner::receiver::{startup_purge_fence_is_newer, startup_retained_checkout_pin};
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::AgentStartupClaim;
use layer2_core::sandbox::ResolvedAgentSkill;
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompletePayload, PurgeAgentSlotPayload, PurgeAgentSlotRequest,
    PurgeAgentSlotResponse,
};
use mongodb::bson::{doc, serialize_to_document, Bson, Document};
use mongodb::options::{ReadConcern, WriteConcern};
use mongodb::{Client, ClientSession, Collection};

mod custody;
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod fixture_pin;
mod open_pin;
mod persistence;

/// Store-owned publication of an Agent startup failure proved by the receiver.
#[async_trait::async_trait]
pub(crate) trait AgentStartupWriteCustody: Send + Sync {
    /// Confirm R1 under the same claim and reserve newer receiver authority
    /// for this operation's deterministic purge.
    async fn reserve_startup_purge(
        &self,
        claim: &AgentStartupClaim,
        rollback: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<AgentPurgePlan>, SandboxStoreError>;

    async fn publish_open_notice(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        notice: layer3_adapter::wire::v4::OpenAgentSignInNotice,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError>;

    async fn schedule_startup_hold(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        retry_not_before_ms: i64,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError>;

    /// Own the transaction and resolve its outcome before reporting settlement.
    async fn publish_failed_startup(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        proof: &StartupRollbackProof,
        cause: RollbackCause,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError>;
}

pub(crate) struct AgentStartupWrites {
    client: Client,
    agents: Collection<Document>,
    custody: std::sync::Arc<dyn AgentStartupWriteCustody>,
    ownership: std::sync::Arc<MongoAgentOwnership>,
}

pub(in crate::sandbox) trait AgentStartupPersistence: Send + Sync {
    fn scope<'a>(
        &'a self,
        claim: &'a AgentStartupClaim,
        scope_is_current: &'a (dyn Fn() -> bool + Sync),
    ) -> Box<dyn StartupAttemptPersistence + 'a>;
}

#[async_trait::async_trait]
pub(in crate::sandbox) trait StartupAttemptPersistence:
    TimeoutPersistence<Error = SandboxStoreError>
{
    async fn read_worktree_refusal(
        &self,
        context: &OperationContext,
    ) -> Result<Option<StartupWorktreeRefusal>, SandboxStoreError>;

    fn observe_worktree_refusal(&self, refusal: StartupWorktreeRefusal);

    async fn server_time_ms(&self) -> Result<Option<i64>, SandboxStoreError>;

    fn observe_startup_hold(&self, retry_not_before_ms: i64);
    fn observe_startup_skill_failure(&self, failure: StartupSkillFailure);

    async fn publish_open_notice(
        &self,
        context: &OperationContext,
        notice: layer3_adapter::wire::v4::OpenAgentSignInNotice,
    ) -> Result<Confirmed<()>, SandboxStoreError>;

    async fn confirmed_rollback_lease(
        &self,
        context: &OperationContext,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError>;

    async fn open_material(&self) -> Result<Option<StartupOpenMaterial>, SandboxStoreError>;

    async fn pin_open_payload(
        &self,
        context: &OperationContext,
        payload: &OpenAgentCompletePayload,
        provenance: &MutationProvenance,
        resolved_skills: Option<&[ResolvedAgentSkill]>,
    ) -> Result<Confirmed<()>, SandboxStoreError>;

    async fn reserve_purge(
        &self,
        context: &OperationContext,
    ) -> Result<Option<AgentPurgePlan>, SandboxStoreError>;

    async fn publish_failed(
        &self,
        context: &OperationContext,
        proof: StartupRollbackProof,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError>;
}

impl AgentStartupPersistence for AgentStartupWrites {
    fn scope<'a>(
        &'a self,
        claim: &'a AgentStartupClaim,
        scope_is_current: &'a (dyn Fn() -> bool + Sync),
    ) -> Box<dyn StartupAttemptPersistence + 'a> {
        Box::new(ScopedTimeout {
            writes: self,
            claim,
            scope_is_current,
            startup_hold: std::sync::OnceLock::new(),
            startup_skill_failure: std::sync::OnceLock::new(),
            worktree_refusal: std::sync::OnceLock::new(),
        })
    }
}

impl AgentStartupWrites {
    pub(crate) fn new(
        client: Client,
        agents: Collection<Document>,
        custody: std::sync::Arc<dyn AgentStartupWriteCustody>,
        ownership: std::sync::Arc<MongoAgentOwnership>,
    ) -> Self {
        Self {
            client,
            agents,
            custody,
            ownership,
        }
    }

    async fn begin(&self) -> Result<ClientSession, SandboxStoreError> {
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(write_unavailable)?;
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .write_concern(WriteConcern::majority())
            .await
            .map_err(write_unavailable)?;
        Ok(session)
    }

    pub(super) async fn server_time_ms(
        &self,
        claim: &AgentStartupClaim,
    ) -> Result<Option<i64>, SandboxStoreError> {
        let fence = i64::try_from(claim.lease.op_fence)
            .map_err(|_| SandboxStoreError::Corrupt("Agent fence is outside BSON range".into()))?;
        let mut rows = self
            .agents
            .aggregate([
                doc! {"$match": {
                    "_id": claim.agent.id.as_str(),
                    "status": "starting",
                    "op_lease.op_id": &claim.lease.op_id,
                    "op_lease.op_fence": fence,
                }},
                doc! {"$project": {"_id": 0, "now_ms": {"$toLong": "$$NOW"}}},
            ])
            .await
            .map_err(write_unavailable)?;
        rows.try_next()
            .await
            .map_err(write_unavailable)?
            .map(|row| {
                row.get_i64("now_ms")
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
            })
            .transpose()
    }
}

fn write_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn write_guard_error(error: GuardedWriteError) -> SandboxStoreError {
    match error {
        GuardedWriteError::Mongo(error) => write_unavailable(error),
        GuardedWriteError::Invalid(error) => SandboxStoreError::Corrupt(error),
    }
}

struct StartupCommit<'a>(&'a mut ClientSession);

impl CommitOperation for StartupCommit<'_> {
    type Error = mongodb::error::Error;

    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        self.0.commit_guarded().await.map_err(Into::into)
    }
}

struct ScopedTimeout<'a> {
    writes: &'a AgentStartupWrites,
    claim: &'a AgentStartupClaim,
    scope_is_current: &'a (dyn Fn() -> bool + Sync),
    startup_hold: std::sync::OnceLock<i64>,
    startup_skill_failure: std::sync::OnceLock<StartupSkillFailure>,
    worktree_refusal: std::sync::OnceLock<StartupWorktreeRefusal>,
}

pub(in crate::sandbox) struct StartupOpenMaterial {
    pub(in crate::sandbox) originating_fence: u64,
    pub(in crate::sandbox) payload: Option<OpenAgentCompletePayload>,
}

// formal: blocked — Encode startup_deadline_guard against MongoDB server time with the driver document macros. | fenced_timeout::driver::startup_deadline_guard_preserves_the_three_timing_modes
fn startup_clock_filter(timing: StartupTiming) -> Document {
    let now = doc! {"$toLong": "$$NOW"};
    let mut clock = vec![doc! {"$gt": ["$op_lease.lease_until_ms", &now]}];
    match startup_deadline_guard(timing) {
        Some(StartupDeadlineGuard::BeforeDeadline) => {
            clock.push(doc! {"$lt": [&now, "$op_lease.deadline_at_ms"]});
        }
        Some(StartupDeadlineGuard::AtOrAfter { headroom_ms }) => clock.push(doc! {
            "$gte": [
                &now,
                {"$subtract": ["$op_lease.deadline_at_ms", headroom_ms]}
            ]
        }),
        None => {}
    }
    doc! {"$expr": {"$and": clock}}
}

pub(in crate::sandbox) fn startup_origin_predicate(
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> Result<Bson, SandboxStoreError> {
    let mut fields = serialize_to_document(lease)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(fields
        .remove("admitted_fence")
        .unwrap_or_else(|| Bson::Document(doc! {"$exists": false})))
}

fn open_fields_match(row: &Document, witness: &Document) -> bool {
    [
        "startup_open_payload",
        "startup_open_provenance",
        crate::store::startup_open::RESOLVED_SKILLS,
        SKILL_FAILURE,
        WORKTREE_REFUSAL,
    ]
    .into_iter()
    .all(|field| {
        witness
            .get(field)
            .is_none_or(|expected| row.get(field) == Some(expected))
    }) && witness
        .get(RECORD_SKILLS)
        .is_none_or(|expected| crate::store::startup_open::record_skills(row) == Some(expected))
}

#[cfg(test)]
#[test]
fn ambiguous_open_readback_rejects_array_wrapped_fields() {
    let identity = doc! {
        "startup_open_payload": {"rt_op_id": "fixture-open"},
        "startup_open_provenance": {"originating_fence": 1_i64},
    };
    assert!(open_fields_match(&identity, &identity));
    for field in ["startup_open_payload", "startup_open_provenance"] {
        let mut wrapped = identity.clone();
        wrapped.insert(field, vec![identity[field].clone()]);
        assert!(!open_fields_match(&wrapped, &identity), "{field}");
    }
}

fn unconfirmed_startup_write() -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent startup write outcome is unconfirmed".into())
}

// formal: core — Classify the exact snapshot commit and sampled scope before mapping an unconfirmed read to the Store error. | fenced_timeout::driver::startup_readback_confirmation
pub(in crate::sandbox) fn confirm_startup_readback<T>(
    commit: CommitResolution<mongodb::error::Error>,
    scope_is_current: bool,
    value: T,
) -> Result<Confirmed<T>, SandboxStoreError> {
    // An unsuccessful readback leaves the original write outcome uncertain.
    startup_readback_confirmation(commit, scope_is_current, value).ok_or_else(unconfirmed_startup_write)
}

impl AgentOperationClaim {
    // formal: blocked — Read the reserved Purge and apply startup_purge_fence_is_newer and the provenance rule. After the guarded send, apply startup_retained_checkout_pin to the parsed legacy adapter refusal.
    pub(super) async fn purge(
        &self,
        worker: &AgentWorker,
        persistence: &dyn StartupAttemptPersistence,
        rollback: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Confirmed<StartupRollbackProof>>, ExecError> {
        let StartupAgentSlot { slot, authority_fence, .. } =
            startup_agent_slot(&rollback.quiescence_target).ok_or(ExecError::MismatchedProof)?;
        if !scope_is_current() {
            return Ok(Some(Confirmed::Superseded));
        }
        let reserved = persistence.reserve_purge(rollback).await?;
        let plan = match startup_purge_reservation(reserved, scope_is_current()) {
            StartupPurgeReservation::Wait => return Ok(None),
            StartupPurgeReservation::Use(plan) => plan,
            StartupPurgeReservation::Superseded => return Ok(Some(Confirmed::Superseded)),
        };
        if !startup_purge_fence_is_newer(authority_fence, plan.authority_fence)
            || !self.matches_provenance(&plan.provenance, plan.authority_fence)
        {
            return Err(ExecError::MismatchedProof);
        }
        let key = rollback.quiescence_key();
        let request = PurgeAgentSlotRequest::new_v4(
            plan.authority_fence,
            PurgeAgentSlotPayload {
                rt_op_id: key.as_str().to_owned(),
                slot: layer3_adapter::AgentSlot::new(slot),
                worktree: Some(self.worktree.clone()),
            },
            plan.provenance,
        );
        let runtime = match self.inspect_claimed_runtime(worker, &rollback.lease).await {
            Ok(runtime) => runtime,
            Err(error) => return Ok(purge_refusal(error)),
        };
        let Some(mut startup) = self.startup.as_deref().cloned() else {
            return Err(ExecError::MismatchedProof);
        };
        startup.lease.phase = OpExecPhase::FencingRollback;
        let custody = worker
            .dependencies
            .store
            .startup_recovery_custody(&startup)
            .await?;
        let mut decision = startup_purge_custody(&custody, None);
        loop {
            match decision {
                StartupPurgeCustody::StaleFence => return Ok(Some(Confirmed::StaleFence)),
                StartupPurgeCustody::Superseded => return Ok(Some(Confirmed::Superseded)),
                StartupPurgeCustody::Send => break,
                StartupPurgeCustody::ReadScope => {
                    decision = startup_purge_custody(&custody, Some(scope_is_current()));
                }
            }
        }
        let reply = match worker
            .dependencies
            .adapter
            .purge_agent_slot(&runtime, &request)
            .await
        {
            Ok(reply) => reply,
            Err(AdapterError::Rejected(error))
                if error.starts_with("agent_purge_checkout_retained: ") =>
            {
                let observed = error
                    .strip_prefix("agent_purge_checkout_retained: ")
                    .and_then(|detail| detail.split_once(": "))
                    .ok_or(ExecError::MismatchedProof)?;
                let effect_key = rollback
                    .keys()
                    .supervisor_operation_key("open_agent_complete");
                let request_sha256 = startup_retained_checkout_pin(
                    effect_key.as_str(),
                    observed,
                    plan.open_payload_sha256,
                )
                .ok_or(ExecError::MismatchedProof)?;
                return Ok(Some(Confirmed::Applied(StartupRollbackProof::Worktree(
                    StartupWorktreeRefusal {
                        effect_key: effect_key.to_string(),
                        request_sha256,
                        detail: observed.1.to_owned(),
                        observed_on_purge: true,
                    },
                ))));
            }
            Err(error) => return Ok(purge_refusal(error)),
        };
        Self::verify_purge_reply(rollback, &request, reply)
            .map(StartupRollbackProof::Purged)
            .map(Confirmed::Applied)
            .map(Some)
    }

    // formal: core — Confirm the exact dispatched reply fence and pass the actual reply key and slot to the quiescence rule. | fenced_timeout::reply_acknowledges_request_fence
    pub(in crate::sandbox) fn verify_purge_reply(
        rollback: &OperationContext,
        request: &PurgeAgentSlotRequest,
        reply: PurgeAgentSlotResponse,
    ) -> Result<QuiescenceProof, ExecError> {
        let StartupAgentSlot { runtime_id, boot_id, .. } =
            startup_agent_slot(&rollback.quiescence_target).ok_or(ExecError::MismatchedProof)?;
        if !reply_acknowledges_request_fence(request.request_identity(), reply.reply_evidence()) {
            return Err(ExecError::MismatchedProof);
        }
        QuiescenceProof::confirm(
            rollback,
            QuiescenceEvidence::AgentSlot {
                authority: QuiescenceAuthority {
                    action_key: reply.receipt.rt_op_id,
                    runtime_generation: rollback.runtime_generation,
                    owner_member: rollback.lease.owner_member.clone(),
                    owner_epoch: rollback.owner_epoch,
                },
                runtime_id: runtime_id.to_owned(),
                boot_id: boot_id.to_owned(),
                slot: reply.receipt.slot.0,
                authority_fence: reply.authority_fence,
                surviving_processes: 0,
            },
        )
        .ok_or(ExecError::MismatchedProof)
    }
}

pub(in crate::sandbox) fn purge_refusal(
    error: AdapterError,
) -> Option<Confirmed<StartupRollbackProof>> {
    match error {
        AdapterError::StaleFence { .. } => Some(Confirmed::StaleFence),
        AdapterError::AccessRevoked => Some(Confirmed::Superseded),
        _ => None,
    }
}
