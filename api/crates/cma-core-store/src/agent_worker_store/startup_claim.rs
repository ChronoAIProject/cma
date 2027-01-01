//! Claim a starting Agent for one member in the caller's transaction.
use std::sync::OnceLock;

use cma_kit_mongo::record_bson;
use futures_util::{future::BoxFuture, TryStreamExt as _};
use layer2_core::{
    agent_ownership::{execution_owner, ScopedCandidate, WorkScope, PROTOCOL_VERSION},
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentStartupClaim, SandboxStoreError},
        Agent, Sandbox,
    },
    AgentId,
};
use mongodb::{
    bson::{
        deserialize_from_bson, deserialize_from_document, doc, serialize_to_document, Bson,
        Document,
    },
    ClientSession,
};

use super::skill_claim::rules::ClaimMember;
use crate::{
    agent_inspection_park::{ClaimPark, CLAIM_PROOF, FIELD},
    agent_log_segments::startup_failure::claim::StartupCommandWitness,
    agent_worker_transaction::startup_parents::{
        fence_startup_receiver, rules::NamedReceiver, FenceOwner, ReadSandbox,
    },
    create_rollback::STARTUP_UNCLAIMED,
    guarded::{
        preempt_with_fence, transition_with_fence, transition_with_fence_where, GuardedWriteError,
        TransitionOutcome,
    },
    CoreStore,
};

pub mod rules;
use rules::{
    assigned_terms, candidate_accepted, claim_access, claim_custody, due_terms,
    first_command_waits, preempted, retry_admitted, same_observation, startup_pin,
    worktree_unstarted, AskedClaim, AssignRefusal, ClaimAccess, ClaimCustody, StoredStartup,
    UnclaimedLease,
};

/// Read the first command of a starting Agent on the caller's session.
pub type ReadFirstCommand<S> =
    for<'a> fn(
        &'a S,
        &'a Document,
        &'a Agent,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<StartupCommandWitness, GuardedWriteError>>;

/// Ask on the caller's session what the park of this Agent permits to its next lease.
pub type ReadClaimPark<S> = for<'a> fn(
    &'a S,
    &'a Document,
    &'a Agent,
    &'a Sandbox,
    &'a ActiveOpLease,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<ClaimPark, SandboxStoreError>>;

/// What the application adds to the claim of a startup.
pub struct StartupClaimSteps<S> {
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_sandbox: ReadSandbox,
    /// The rows of the members, and what the row of an ended one shows.
    pub members: &'static str,
    pub ended_member: fn() -> Document,
    pub first_command: ReadFirstCommand<S>,
    /// Present while every Agent belongs to one instance.
    pub fence_owner: Option<FenceOwner<S>>,
    /// Present while Agents are parked after a failed inspection.
    pub park: Option<ReadClaimPark<S>>,
    pub owner_fields: fn(&S, &AgentId, &mut Document) -> Result<(), SandboxStoreError>,
}

/// One startup that a member asks for.
pub struct AskedStartup<'a> {
    pub scope: &'a WorkScope<'a>,
    pub candidate: &'a ScopedCandidate<AgentId>,
    pub now: &'a str,
    pub retry_revision: Option<u64>,
    /// The lease that the first attempt of this claim found.
    pub observed: &'a OnceLock<ActiveOpLease>,
}

/// Whether this process may ask for the candidate as a member of the scope.
// formal: core — Accept a candidate of the scope only for a named member of the present protocol. | Work scope and Rust strings | The scope checks the placement of the candidate first. | agent_worker_store::startup_claim::rules::candidate_accepted
pub fn startup_scope_accepted(
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
    local: Option<&str>,
) -> bool {
    let asks = ClaimMember {
        protocol: scope.protocol,
        member: scope.member_instance_id,
        blank: scope.member_instance_id.is_empty(),
        local,
    };
    let placed = scope.accepts(candidate);
    candidate_accepted(placed, &asks, PROTOCOL_VERSION, STARTUP_UNCLAIMED)
}

impl CoreStore {
    /// Claim this startup, or leave it unchanged for another attempt.
    // formal: core — Give a due startup to one member below its live parents, with its receiver, in the order of the old claim. | MongoDB driver, BSON and typed records | Also decided by agent_worker_store::startup_claim::rules::claim_custody, agent_worker_store::startup_claim::rules::same_observation, agent_worker_store::startup_claim::rules::retry_admitted, agent_worker_store::startup_claim::rules::first_command_waits, agent_worker_store::startup_claim::rules::worktree_unstarted, agent_worker_store::startup_claim::rules::preempted. | agent_worker_store::startup_claim::rules::claim_access
    pub async fn claim_startup<S: Sync>(
        &self,
        (store, steps): (&S, &StartupClaimSteps<S>),
        asked: &AskedStartup<'_>,
        session: &mut ClientSession,
    ) -> Result<Option<AgentStartupClaim>, GuardedWriteError> {
        let member = asked.scope.member_instance_id;
        let predicate = due_startup(asked)?;
        let agents = self.agents();
        let mut cursor = agents
            .aggregate([
                doc! {"$match": &predicate},
                doc! {"$set": {"claim_time": "$$NOW"}},
            ])
            .session(&mut *session)
            .await?;
        let Some(row) = cursor.stream(session).try_next().await? else {
            return Ok(None);
        };
        let mut agent = (steps.read_agent)(&row).map_err(invalid)?;
        let now_ms = row.get_datetime("claim_time").map_err(invalid)?;
        let now_ms = now_ms.timestamp_millis();
        let stored_lease = row.get_document("op_lease").map_err(invalid)?;
        let original: ActiveOpLease =
            deserialize_from_document(stored_lease.clone()).map_err(invalid)?;
        let startup = StoredStartup {
            kind: original.op_kind,
            id: &original.op_id,
            owner: &original.owner_member,
            until_ms: original.lease_until_ms,
        };
        match claim_access(&startup, now_ms, member, STARTUP_UNCLAIMED) {
            ClaimAccess::Refused => return Ok(None),
            ClaimAccess::Expired => {}
            ClaimAccess::EndedMember => {
                let mut ended = (steps.ended_member)();
                ended.insert("_id", &original.owner_member);
                let ended = self
                    .named_rows(steps.members)
                    .find_one(ended)
                    .projection(doc! {"_id": 1})
                    .session(&mut *session)
                    .await?;
                if ended.is_none() {
                    return Ok(None);
                }
            }
        }
        let Some(hierarchy) = self
            .startup_hierarchy(&agent, steps.read_sandbox, session)
            .await?
        else {
            return Ok(None);
        };
        let base_commit = hierarchy.worktree.base_commit.as_str();
        let owner = original.owner_member.as_str();
        let custody = claim_custody(owner, member, STARTUP_UNCLAIMED, base_commit);
        let first = asked.observed.get();
        let first = first.map(|first| (first, first.deadline_at_ms));
        if !same_observation(first, &original, custody, now_ms, |first, stored| {
            first == stored
        }) {
            return Ok(None);
        }
        asked.observed.get_or_init(|| original.clone());
        let retry = asked.retry_revision.is_some();
        if !retry_admitted(retry, agent.has_no_runtime_effects(), base_commit) {
            return Ok(None);
        }
        let first = (steps.first_command)(store, &row, &agent, session).await?;
        if !first_command_waits(first.receipt.is_some(), first.pending) {
            return Ok(None);
        }
        let owner = steps.fence_owner.and_then(|_| execution_owner());
        let receiver_epoch = owner.map(|owner| owner.epoch);
        let receiver = NamedReceiver {
            agent: agent.id.as_str(),
            member,
            epoch: receiver_epoch,
        };
        if !fence_startup_receiver(store, steps.fence_owner, receiver, session).await? {
            return Ok(None);
        }
        if !worktree_unstarted(hierarchy.worktree.status) {
            return Ok(None);
        }
        if !self.pin_startup_hierarchy(&hierarchy, session).await? {
            return Ok(None);
        }
        // Recheck the exact scoped observation and expiry before assigning custody.
        let fence = original.op_fence;
        let pinned = self
            .pin_startup_claim(&agent, fence, stored_lease, predicate, session)
            .await?;
        if !matches!(pinned, TransitionOutcome::Applied) {
            return Ok(None);
        }
        let epoch = record_bson(&receiver_epoch).map_err(invalid)?;
        let lease = claimed_lease(original, custody, member, now_ms)?;
        let mut fields = doc! {"startup_receiver_epoch": epoch};
        if let Some(park) = steps.park {
            let sandbox = &hierarchy.sandbox;
            let park = park(store, &row, &agent, sandbox, &lease, session).await;
            if !claim_past_park(park.map_err(invalid)?, &mut fields)? {
                return Ok(None);
            }
            // Confirmation matches the proof to this claim's owner epoch, as for control claims.
            // The receiver fence above proved that owner, so this cannot refuse.
            (steps.owner_fields)(store, &agent.id, &mut fields).map_err(invalid)?;
        }
        let id = agent.id.as_str();
        let written = if matches!(custody, ClaimCustody::First | ClaimCustody::Waited) {
            fields.insert("op_lease.owner_member", &lease.owner_member);
            fields.insert("op_lease.lease_until_ms", lease.lease_until_ms);
            fields.insert("op_lease.deadline_at_ms", lease.deadline_at_ms);
            let fields = doc! {"$set": fields};
            let updated =
                transition_with_fence(&agents, session, id, lease.op_fence, "starting", fields);
            matches!(updated.await?, TransitionOutcome::Applied)
        } else {
            let next = serialize_to_document(&lease).map_err(invalid)?;
            let updated =
                preempt_with_fence(&agents, session, id, next, doc! {"$set": fields}).await?;
            preempted(updated, lease.op_fence)
        };
        if !written {
            return Ok(None);
        }
        let startup_open_payload = row
            .get("startup_open_payload")
            .cloned()
            .map(deserialize_from_bson)
            .transpose()
            .map_err(invalid)?;
        agent.hydrate_operation_lease(Some(lease.clone()));
        Ok(Some(AgentStartupClaim {
            lease,
            receiver_epoch,
            agent,
            sandbox: hierarchy.sandbox,
            sandbox_fence: hierarchy.sandbox_fence,
            workspace: hierarchy.workspace,
            workspace_fence: hierarchy.workspace_fence,
            worktree: hierarchy.worktree,
            first_command: first.receipt,
            first_command_hold: first.hold,
            startup_open_payload,
        }))
    }

    /// Count this claim on the row that was read, while the predicate still selects it.
    // formal: core — Repeat the observed revision, lease and predicate with the guarded write. | MongoDB driver and BSON | The guarded write compares the fence and the status. The predicate is the one of the read. Also decided by agent_worker_store::startup_claim::rules::due_terms. | agent_worker_store::startup_claim::rules::startup_pin
    pub async fn pin_startup_claim(
        &self,
        agent: &Agent,
        fence: u64,
        lease: &Document,
        predicate: Document,
        session: &mut ClientSession,
    ) -> Result<TransitionOutcome, GuardedWriteError> {
        let revision = i64::try_from(agent.revision).map_err(invalid)?;
        let pin = startup_pin(agent.id.as_str(), fence, revision, lease);
        transition_with_fence_where(
            &self.agents(),
            session,
            pin.agent,
            pin.fence,
            pin.status,
            doc! {"$and": [predicate, {"revision": pin.revision, "op_lease": pin.lease}]},
            doc! {"$inc": {"agent_startup_claim_revision": pin.counted}},
        )
        .await
    }
}

/// The due row of this candidate, with a lease that ended or belongs to another member.
// formal: core — Select the asked startup by the clock of the server. | BSON | Write every proved term. A ready time that is no date becomes null and is refused. | agent_worker_store::startup_claim::rules::due_terms
fn due_startup(asked: &AskedStartup<'_>) -> Result<Document, GuardedWriteError> {
    let (scope, candidate) = (asked.scope, asked.candidate);
    let asked = AskedClaim {
        agent: candidate.id.as_str(),
        sandbox: candidate.sandbox_id.as_str(),
        shard: candidate.shard_id,
        served: scope.buckets,
        member: scope.member_instance_id,
        now: asked.now,
        retry_revision: asked.retry_revision,
    };
    let terms = due_terms(&asked, STARTUP_UNCLAIMED);
    let buckets: Vec<_> = terms.served.iter().copied().map(i32::from).collect();
    let ready_at = doc! {"$dateFromString": {
        "dateString": "$work_ready_at", "onError": null, "onNull": null,
    }};
    let mut predicate = doc! {
        "_id": terms.agent,
        "sandbox_id": terms.sandbox,
        "shard_id": {"$eq": i32::from(terms.shard), "$in": buckets},
        "status": terms.status,
        "work_ready_at": {"$lte": terms.ready_by},
        "op_lease.op_kind": terms.kind,
        (terms.cleanups.0): {"$exists": false},
        (terms.cleanups.1): {"$exists": false},
        "$expr": {"$and": [
            {"$or": [
                {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                {"$and": [
                    {"$ne": ["$op_lease.owner_member", {"$literal": terms.closed_owners.0}]},
                    {"$ne": ["$op_lease.owner_member", {"$literal": terms.closed_owners.1}]},
                ]},
            ]},
            {"$ne": [ready_at.clone(), null]},
            {"$lte": [ready_at, "$$NOW"]},
        ]},
    };
    if let Some(revision) = terms.revision {
        predicate.insert("revision", i64::try_from(revision).map_err(invalid)?);
    }
    Ok(predicate)
}

/// The lease with which this member holds the startup.
// formal: core — Assign an unclaimed startup, or advance the fence of a held one. | ActiveOpLease and error text | Admission reserves the operation and its fence before any member owns the row. A startup that waited for its parent begins its own budget here. | agent_worker_store::startup_claim::rules::assigned_terms
pub fn claimed_lease(
    original: ActiveOpLease,
    custody: ClaimCustody,
    member: &str,
    now_ms: i64,
) -> Result<ActiveOpLease, GuardedWriteError> {
    let budget = match custody {
        ClaimCustody::Own => {
            let next = original.reacquire_expired(now_ms);
            return next.ok_or_else(|| invalid("invalid startup custody reacquisition"));
        }
        ClaimCustody::Other => {
            let next = original.take_over(member.to_owned(), now_ms);
            return next.ok_or_else(|| invalid("invalid startup custody takeover"));
        }
        ClaimCustody::First => None,
        ClaimCustody::Waited => {
            let budget = original.op_kind.hard_deadline().as_millis();
            Some(i64::try_from(budget).map_err(invalid)?)
        }
    };
    let unclaimed = UnclaimedLease {
        fence: original.op_fence,
        origin: original.originating_fence(),
        phase: original.phase,
        deadline_ms: original.deadline_at_ms,
    };
    let duration = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).map_err(invalid)?;
    let terms = assigned_terms(&unclaimed, now_ms, duration, budget);
    let (lease_until_ms, deadline_at_ms) = terms.map_err(|refusal| {
        invalid(match refusal {
            AssignRefusal::NotAdmitted => "invalid unclaimed startup lease",
            AssignRefusal::Lease => "invalid startup custody",
            AssignRefusal::Deadline => "invalid startup deadline",
        })
    })?;
    let mut assigned = original;
    assigned.lease_until_ms = lease_until_ms;
    assigned.deadline_at_ms = deadline_at_ms;
    assigned.owner_member = member.to_owned();
    Ok(assigned)
}

/// Add the proof of the park that this claim passes. False means that the park holds the Agent.
// formal: blocked — Bind an admitted retry to the claim, and store that every other claim had no park. | BSON Document inside ClaimPark | The marker is stored unchanged beside its proof. | startup_claim::every_answer_of_the_park_has_its_fields
pub fn claim_past_park(park: ClaimPark, fields: &mut Document) -> Result<bool, GuardedWriteError> {
    let proof = match park {
        ClaimPark::Hold => return Ok(false),
        ClaimPark::Proceed => Bson::Null,
        ClaimPark::Retry(marker) => {
            let id = marker.get_str("id").map_err(invalid)?;
            let binding = marker.get_document("binding").map_err(invalid)?;
            let proof = doc! {"id": id, "binding": binding};
            fields.insert(FIELD, marker);
            proof.into()
        }
    };
    fields.insert(CLAIM_PROOF, proof);
    Ok(true)
}

// formal: blocked — Report an unreadable startup with the text of its reader. | Rust formatting | The text is kept. | startup_claim::a_damaged_startup_is_not_claimed
fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}
