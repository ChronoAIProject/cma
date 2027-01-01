//! Claim the pending skill of an Agent for one member, in one transaction with its receiver and its parent.
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use cma_kit_mongo::{
    retry::contention_backoff,
    transactions::{is_transient, CommitResolution},
};
use futures_util::{future::BoxFuture, TryStreamExt as _};
use layer2_core::{
    agent_ownership::{execution_authority, Authority, ScopedCandidate, WorkScope},
    rfc3339_at,
    sandbox::{store::SandboxStoreError, Agent, Workspace},
    seconds_from_rfc3339, AgentId,
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    error::Error,
    ClientSession,
};

use super::work_claim::rules::next_revision;
use crate::{
    agent_capacity_recovery::source::envelope_filter,
    agent_inspection_park::settlement::AdmittedSession,
    agent_log_segments::{
        active_proof::stored::carry_claim, log_store::AgentLogs, ordinary,
        read_observation::ReadPort, TransactionLogError,
    },
    agent_log_storage::legacy_append::carry_integrity_for_revision,
    agent_stop_evidence::rules::required_value,
    agent_worker_transaction::startup_parents::{
        fence_startup_receiver, rules::NamedReceiver, FenceOwner, ReadSandbox,
    },
    guarded::{lifecycle_admission_filter, GuardedWriteError},
    sandbox_storage::{
        agent_records::agent_replacement_fields, retirement_receipt::TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::{
        guarded::{with_member_permit, GuardedSession, GuardedTerminal as _},
        publication::{commit_transaction, start_transaction},
    },
    work_lease_renewal::rules::renewal_expiry_millis,
    work_publication::{self, rules::FenceFailure, FenceError},
    work_schema::envelope,
    worktrees::rules::cas_matched_one,
    CoreStore,
};

pub mod due;
pub mod rules;
use due::{due_filter, skill_scope_accepted};
use rules::{
    attempt_ended, attempt_left, authority_covers, claim_end, claim_expiry, claim_fence,
    claim_owner, claim_reply, claim_starts, claim_step, driver_leave, skill_parent_guard,
    still_due, ClaimOwner, HeldAuthority,
};

/// Open a session that may write for this member. The application owns the admission and its wait.
pub type OpenClaimSession<S> =
    for<'a> fn(&'a S, Option<&'a str>) -> BoxFuture<'a, Result<AdmittedSession, SandboxStoreError>>;

/// What the application adds to the claim of a skill.
pub struct SkillClaimSteps<S> {
    pub open: OpenClaimSession<S>,
    pub read_sandbox: ReadSandbox,
    pub create_owns_workspace: fn(&Document, &Workspace) -> bool,
    /// Present while every Agent belongs to one instance.
    pub fence_owner: Option<FenceOwner<S>>,
    pub owner_fields: fn(&S, &AgentId, &mut Document) -> Result<(), SandboxStoreError>,
}

/// One pending skill that a member asks for.
pub struct AskedSkill<'a> {
    pub scope: &'a WorkScope<'a>,
    pub candidate: &'a ScopedCandidate<AgentId>,
    /// The member that this process is.
    pub local: Option<&'a str>,
    pub now: SystemTime,
    pub lease_duration: Duration,
}

/// Claim the skill, and answer without an Agent when another member or a change came first.
// formal: core — Start only an accepted claim, write under the owner of the Agent, and repeat an attempt only while it left nothing behind. | MongoDB driver, clock and the session of the caller | The checks come before the first session, and the last attempt without an answer is a conflict. Also decided by agent_worker_store::skill_claim::rules::claim_owner. | agent_worker_store::skill_claim::rules::claim_starts
pub async fn claim_skill<S: Sync, P: ReadPort>(
    core: &CoreStore,
    application: (AgentLogs<'_, S, P>, &SkillClaimSteps<S>),
    asked: &AskedSkill<'_>,
) -> Result<Option<Agent>, SandboxStoreError> {
    let (store, steps) = application;
    let accepted = skill_scope_accepted(asked.scope, asked.local);
    let in_scope = asked.scope.accepts(asked.candidate);
    if !claim_starts(accepted, in_scope, asked.lease_duration.as_secs()) {
        return Ok(None);
    }
    let authority = covering_authority(asked);
    let token = authority.as_ref().map(|authority| &authority.token);
    let held = token.map(|token| token.epoch);
    let epoch = match claim_owner(steps.fence_owner.is_some(), held) {
        ClaimOwner::Refused => return Ok(None),
        ClaimOwner::Unowned => None,
        ClaimOwner::Epoch(epoch) => Some(epoch),
    };
    let member = token.map(|token| token.instance_id.as_str());
    let now = rfc3339_at(asked.now);
    for number in 0..TRANSACTION_ATTEMPTS {
        contention_backoff(number).await;
        let (mut session, admission) = (steps.open)(store.application, member).await?;
        let attempt = attempt(core, application, asked, &now, epoch, &mut session);
        if let Some(claimed) = with_member_permit(admission, attempt).await? {
            return Ok(claimed);
        }
    }
    Err(SandboxStoreError::Conflict)
}

/// The authority of the running task, when it covers this claim.
// formal: core — Use only a current authority that is placed on the Agent and the Sandbox of the claim. | Layer 2 ownership authority | Every other authority counts as none. | agent_worker_store::skill_claim::rules::authority_covers
fn covering_authority(asked: &AskedSkill<'_>) -> Option<Arc<Authority>> {
    let authority = execution_authority()?;
    let (scope, candidate) = (asked.scope, asked.candidate);
    let token = &authority.token;
    let placed = authority.placement_target();
    let held = HeldAuthority {
        current: authority.is_current(),
        member: token.instance_id.as_str(),
        protocol: token.protocol,
        agent: token.agent_id.as_str(),
        placed: placed.map(|target| (target.agent_id.as_str(), target.sandbox_id.as_str())),
    };
    let covers = authority_covers(
        &held,
        scope.member_instance_id,
        scope.protocol,
        candidate.id.as_str(),
        candidate.sandbox_id.as_str(),
    );
    covers.then_some(authority)
}

/// Run one attempt. Without an answer it left nothing behind, and another one may follow.
// formal: core — Commit only a claimed skill, and end the transaction before every other answer. | MongoDB driver | A transaction that did not begin is not aborted, and a failed abort is the answer. Also decided by agent_worker_store::skill_claim::rules::driver_leave, agent_worker_store::skill_claim::rules::claim_reply, agent_worker_store::skill_claim::rules::claim_end, agent_worker_store::skill_claim::rules::attempt_left, agent_worker_store::skill_claim::rules::attempt_ended. | agent_worker_store::skill_claim::rules::claim_step
async fn attempt<S: Sync, P: ReadPort>(
    core: &CoreStore,
    application: (AgentLogs<'_, S, P>, &SkillClaimSteps<S>),
    asked: &AskedSkill<'_>,
    now: &str,
    epoch: Option<u64>,
    session: &mut GuardedSession,
) -> Result<Option<Option<Agent>>, SandboxStoreError> {
    if let Err(error) = start_transaction(session).await {
        return attempt_left(driver_leave(error, is_transient), unavailable);
    }
    let claimed = claim_in_transaction(core, application, asked, now, epoch, session).await;
    let conflict = |refusal: &SandboxStoreError| matches!(refusal, SandboxStoreError::Conflict);
    let agent = match claim_step(claimed, conflict, is_transient) {
        Ok(agent) => agent,
        Err(leave) => {
            session.abort_guarded().await.map_err(unavailable)?;
            return attempt_left(leave, unavailable);
        }
    };
    let resolution: CommitResolution<Error> = commit_transaction(session).await;
    attempt_ended(claim_end(agent, claim_reply(resolution)), unavailable)
}

/// Claim the skill on the caller's transaction, or leave the row unchanged.
// formal: core — Claim a skill that is still due, below its receiver, its work claims and an active Sandbox, and keep its log proof. | MongoDB driver, BSON and typed records | Every step stays in the order of the old claim, and each refused step ends it. Also decided by agent_worker_store::skill_claim::rules::claim_expiry, agent_worker_store::work_claim::rules::next_revision, work_lease_renewal::rules::renewal_expiry_millis, agent_worker_store::skill_claim::rules::claim_fence, agent_stop_evidence::rules::required_value, worktrees::rules::cas_matched_one. | agent_worker_store::skill_claim::rules::still_due
pub async fn claim_in_transaction<S: Sync, P: ReadPort>(
    core: &CoreStore,
    (store, steps): (AgentLogs<'_, S, P>, &SkillClaimSteps<S>),
    asked: &AskedSkill<'_>,
    now: &str,
    epoch: Option<u64>,
    session: &mut ClientSession,
) -> Result<Option<Agent>, FenceError> {
    let (scope, candidate) = (asked.scope, asked.candidate);
    let mut predicate = due_filter(scope, now);
    predicate.insert("sandbox_id", candidate.sandbox_id.as_str());
    predicate.insert("shard_id", i32::from(candidate.shard_id));
    predicate.insert("_id", candidate.id.as_str());
    let agents = core.agents();
    let mut cursor = agents
        .aggregate([
            doc! {"$match": &predicate},
            doc! {"$set": {"skill_claim_time": "$$NOW"}},
        ])
        .session(&mut *session)
        .await?;
    let Some(row): Option<Document> = cursor.stream(&mut *session).try_next().await? else {
        return Ok(None);
    };
    let current = P::read_agent(&row)?;
    if !still_due(
        (current.id.as_str(), current.sandbox_id.as_str()),
        (candidate.id.as_str(), candidate.sandbox_id.as_str()),
        current.operation_lease().is_some(),
        current.work.skill_is_due(now),
    ) {
        return Ok(None);
    }
    let server_time = row.get_datetime("skill_claim_time").map_err(corrupt)?;
    let end = claim_expiry(
        server_time.timestamp_millis(),
        asked.lease_duration.as_millis(),
    );
    let end = DateTime::from_millis(required_value(end, SandboxStoreError::Conflict)?);
    let mut next = current.clone();
    let holder = scope.member_instance_id.to_owned();
    next.work
        .claim_skill(holder, now, rfc3339_at(end.to_system_time()))
        .map_err(corrupt)?;
    next.revision = required_value(next_revision(current.revision), SandboxStoreError::Conflict)?;

    let receiver = NamedReceiver {
        agent: current.id.as_str(),
        member: scope.member_instance_id,
        epoch,
    };
    if !fence_startup_receiver(store.application, steps.fence_owner, receiver, session).await? {
        return Ok(None);
    }
    work_publication::fence_transaction(
        core,
        session,
        steps.create_owns_workspace,
        steps.read_sandbox,
    )
    .await?;
    // Share the parent write with retirement so an old snapshot cannot begin
    // a receiver effect after the Sandbox has been sealed.
    let guarded = core
        .sandboxes()
        .update_one(
            claimed_parent(&current)?,
            doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
        )
        .session(&mut *session)
        .await?;
    if !cas_matched_one(guarded.matched_count) {
        return Ok(None);
    }

    if let Some((head, _)) = ordinary::source(store, &current, &row, session).await? {
        carry_claim(store, &head, &current, &next, session).await?;
    }
    let mut fields = agent_replacement_fields(&next)?;
    (steps.owner_fields)(store.application, &current.id, &mut fields)?;
    carry_integrity_for_revision(&row, &current, &next, &mut fields)?;
    let envelope = envelope_filter::<P>(&current, &row)?;
    let lease = required_value(next.work.lease.as_ref(), SandboxStoreError::Conflict)?;
    let end = renewal_expiry_millis(seconds_from_rfc3339(&lease.expires_at));
    let end = DateTime::from_millis(required_value(end, SandboxStoreError::Conflict)?);
    let filter = lifecycle_admission_filter(
        current.id.as_str(),
        claim_fence(current.operation_fence()),
        "ready",
        doc! {"$and": [envelope, predicate, {"$expr": {"$gt": [end, "$$NOW"]}}]},
    )?;
    let written = agents
        .update_one(filter, doc! {"$set": fields})
        .session(session)
        .await?;
    if !cas_matched_one(written.matched_count) {
        return Ok(None);
    }
    Ok(Some(next))
}

/// The active Sandbox of this Agent, outside every retirement and capture.
// formal: core — Select the exact active Sandbox of the claimed Agent outside retirement and capture. | BSON Document and work authority chain | Apply the supported schema and the worker's existing authority fence on the same row. Also decided by work_publication::rules::claim_applies. | agent_worker_store::skill_claim::rules::skill_parent_guard
pub fn claimed_parent(agent: &Agent) -> Result<Document, SandboxStoreError> {
    let guard = skill_parent_guard(agent.sandbox_id.as_str(), agent.owner.as_str());
    let mut parent = doc! {
        "_id": guard.sandbox,
        "owner": guard.owner,
        "status": guard.status,
        "document_schema_version": envelope::versions(),
    };
    for field in guard.absent {
        parent.insert(field, doc! {"$exists": false});
    }
    parent.insert(guard.empty_capture, Bson::Null);
    work_publication::sandbox(parent, guard.sandbox)
}

// The impls name the type itself, because the proof inventory cannot assign an impl on an alias.
impl From<GuardedWriteError> for FenceFailure<SandboxStoreError, Error> {
    // formal: blocked — Report refused evidence as damaged and keep the driver error. | Guarded write error with a MongoDB driver payload | Each of the two categories keeps its payload. | skill_claim_effects::each_step_error_keeps_its_category
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(detail) => Self::Domain(SandboxStoreError::Corrupt(detail)),
        }
    }
}

impl From<TransactionLogError> for FenceFailure<SandboxStoreError, Error> {
    // formal: blocked — Keep the category and the payload of the log error. | Agent log error with a MongoDB driver payload | Each of the two categories keeps its name and its payload. | skill_claim_effects::each_step_error_keeps_its_category
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

// formal: blocked — Report a driver error as unavailable with its text. | MongoDB driver error | The text is kept. | skill_claim_effects::only_a_passing_error_runs_the_claim_again
pub(super) fn unavailable(error: Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: blocked — Report an unreadable claim with the text of its reader. | Rust formatting | The text is kept. | skill_claim_effects::a_damaged_row_is_reported
fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

impl From<Option<&Bson>> for rules::StoredShard {
    // formal: blocked — Name the type of the stored shard number and copy the number. | BSON value | The verifier does not see the value; the test stores every BSON type. | skill_claim::each_stored_type_is_read_as_its_shard
    fn from(value: Option<&Bson>) -> Self {
        match value {
            Some(Bson::Int32(number)) => Self::Int32(*number),
            Some(Bson::Int64(number)) => Self::Int64(*number),
            _ => Self::Other,
        }
    }
}
