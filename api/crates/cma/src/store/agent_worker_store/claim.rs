//! Fenced Agent writer claims and exact Workspace wait recovery.
use std::time::SystemTime;

use crate::store::{
    agent_failure_pacing, agent_inspection_park, agent_worker_transaction, agents,
    child_writer_claims::persist_observed,
    sandbox_mongo::{MongoSandboxStore, TRANSACTION_ATTEMPTS},
};
use cma_am_mongo_primitives::guarded::{
    preempt_with_fence, transition_with_fence_where, GuardedWriteError, PreemptionOutcome,
    TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use cma_core_store::operation_rules::startup_claim_rules::{
    claim_access, claim_custody, claim_scope_admits, claim_step, due_terms, first_command_waits,
    lease_change, observation_stands, retry_admitted, startup_pin, worktree_unstarted, AskedClaim,
    AssignRefusal, ClaimAccess, ClaimCustody, ClaimFacts, ClaimScope, ClaimStep, LeaseChange,
    StoredStartup, UnclaimedLease,
};
use layer2_core::agent_ownership::{execution_owner, ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::startup_custody::same_lease;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{
    store::{
        AgentStartupClaim, AgentWorkClaimDetail as ClaimDetail, AgentWorkClaimError,
        AgentWorkerStore, SandboxStoreError,
    },
    Agent, AgentStatus,
};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

use crate::store::agent_log_segments::admission::first_message::StartupCommandWitness;
use crate::store::agent_worker_transaction::prepared_open_ready::StartupHierarchy;

struct StartupRow {
    document: Document,
    agent: Agent,
    lease: ActiveOpLease,
    now_ms: i64,
}

struct StartupClaimSeen {
    row: Option<Option<StartupRow>>,
    access: ClaimAccess,
    custody: ClaimCustody,
    member_ended: Option<bool>,
    hierarchy: Option<Option<StartupHierarchy>>,
    observed: Option<bool>,
    retry_admitted: bool,
    first_command: Option<StartupCommandWitness>,
    receiver: Option<bool>,
    worktree_unstarted: bool,
    parents_pinned: Option<bool>,
    claim_pinned: Option<bool>,
    lease: Option<ActiveOpLease>,
    past_park: Option<bool>,
    owner_named: bool,
    written: Option<bool>,
}

impl StartupClaimSeen {
    // formal: no decision — Store each later observation in the claim transaction.
    fn new() -> Self {
        Self {
            row: None,
            access: ClaimAccess::Refused,
            custody: ClaimCustody::Other,
            member_ended: None,
            hierarchy: None,
            observed: None,
            retry_admitted: false,
            first_command: None,
            receiver: None,
            worktree_unstarted: false,
            parents_pinned: None,
            claim_pinned: None,
            lease: None,
            past_park: None,
            owner_named: false,
            written: None,
        }
    }

    // formal: core — Carry the transaction's observations and check whether its first command still waits. | cma_core_store::operation_rules::startup_claim_rules::first_command_waits
    fn facts(
        &self,
        park: Option<()>,
    ) -> ClaimFacts<'_, StartupRow, StartupHierarchy, StartupCommandWitness, ActiveOpLease, ()>
    {
        ClaimFacts {
            startup: self.row.as_ref().map(Option::as_ref),
            access: self.access,
            custody: self.custody,
            member_ended: self.member_ended,
            parents: self.hierarchy.as_ref().map(Option::as_ref),
            observed: self.observed,
            retry_admitted: self.retry_admitted,
            first_command: self.first_command.as_ref().map(|first| {
                (
                    first,
                    first_command_waits(first.receipt.is_some(), first.pending),
                )
            }),
            receiver: self.receiver,
            worktree_unstarted: self.worktree_unstarted,
            parents_pinned: self.parents_pinned,
            claim_pinned: self.claim_pinned,
            lease: self.lease.as_ref(),
            park,
            past_park: self.past_park,
            owner_named: self.owner_named,
            written: self.written,
        }
    }
}

impl MongoSandboxStore {
    // formal: blocked — Enter the numbered claim transaction for the accepted scope. | Work placement and MongoDB session | claim_scope_admits uses the actual candidate placement, member and local manager before the transaction. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
    pub(super) async fn claim_startup_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        retry_revision: Option<u64>,
    ) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
        let facts = ClaimScope {
            placed: scope.accepts(candidate),
            protocol: scope.protocol,
            member: scope.member_instance_id,
            local: self.agent_manager_instance.as_deref(),
        };
        if !claim_scope_admits(&facts, PROTOCOL_VERSION, agents::STARTUP_UNCLAIMED) {
            return Ok(None);
        }
        let now = layer2_core::rfc3339_at(now);
        super::startup_claim_transaction::claim(self, scope, candidate, &now, retry_revision).await
    }

    // formal: blocked — Execute each numbered startup claim read, pin and write in the existing session. | MongoDB transactions and BSON | claim_step chooses the order from the observed row, parents, receiver, park and write result. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
    pub(super) async fn try_claim_startup(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: &str,
        retry_revision: Option<u64>,
        observed: &std::sync::OnceLock<ActiveOpLease>,
        session: &mut ClientSession,
    ) -> Result<Option<AgentStartupClaim>, GuardedWriteError> {
        use futures_util::TryStreamExt as _;

        let member = scope.member_instance_id;
        let asked = AskedClaim {
            agent: candidate.id.as_str(),
            sandbox: candidate.sandbox_id.as_str(),
            shard: candidate.shard_id,
            served: scope.buckets,
            member,
            now,
            retry_revision,
        };
        let predicate = startup_due_filter(&asked)?;
        let park = self.agent_inspection_parking.then_some(());
        let mut seen = StartupClaimSeen::new();
        let mut receiver_epoch = None;
        let mut fields = Document::new();
        loop {
            match claim_step(&seen.facts(park)) {
                ClaimStep::ReadStartup => {
                    let mut cursor = self
                        .agents
                        .aggregate([
                            doc! {"$match": &predicate},
                            doc! {"$set": {"claim_time": "$$NOW"}},
                        ])
                        .session(&mut *session)
                        .await?;
                    let row = cursor.stream(session).try_next().await?;
                    seen.row = Some(row.map(decode_startup_row).transpose()?);
                    if let Some(Some(row)) = &seen.row {
                        let startup = StoredStartup {
                            kind: row.lease.op_kind,
                            id: &row.lease.op_id,
                            owner: &row.lease.owner_member,
                            until_ms: row.lease.lease_until_ms,
                        };
                        seen.access =
                            claim_access(&startup, row.now_ms, member, agents::STARTUP_UNCLAIMED);
                    }
                }
                ClaimStep::ReadMember(row) => {
                    let members = self
                        .client
                        .database(&self.agents.namespace().db)
                        .collection::<Document>(crate::store::agent_ownership::MEMBERS);
                    let mut termination =
                        crate::store::agent_ownership::terminated_incarnation_filter();
                    termination.insert("_id", &row.lease.owner_member);
                    let ended = members
                        .find_one(termination)
                        .projection(doc! {"_id": 1})
                        .session(&mut *session)
                        .await?;
                    seen.member_ended = Some(ended.is_some());
                }
                ClaimStep::ReadParents(row) => {
                    seen.hierarchy = Some(
                        agent_worker_transaction::startup_hierarchy(self, &row.agent, session)
                            .await?,
                    );
                }
                ClaimStep::Observe(row, hierarchy) => {
                    let base_commit = &hierarchy.worktree.base_commit;
                    let custody = claim_custody(
                        &row.lease.owner_member,
                        member,
                        agents::STARTUP_UNCLAIMED,
                        base_commit,
                    );
                    let first = observed
                        .get()
                        .map(|first| (same_lease(first, &row.lease), first.deadline_at_ms));
                    let stands = observation_stands(first, custody, row.now_ms);
                    observed.get_or_init(|| row.lease.clone());
                    let admitted = retry_admitted(
                        asked.retry_revision.is_some(),
                        row.agent.has_no_runtime_effects(),
                        base_commit,
                    );
                    let unstarted = worktree_unstarted(hierarchy.worktree.status);
                    seen.observed = Some(stands);
                    seen.custody = custody;
                    seen.retry_admitted = admitted;
                    seen.worktree_unstarted = unstarted;
                }
                ClaimStep::ReadFirstCommand(row) => {
                    let first = crate::store::agent_log_segments::admission::first_message::command_witness(
                        self, &row.document, &row.agent, session,
                    ).await?;
                    seen.first_command = Some(first);
                }
                ClaimStep::FenceReceiver(row) => {
                    receiver_epoch = self
                        .agent_ownership
                        .as_ref()
                        .and_then(|_| execution_owner())
                        .map(|owner| owner.epoch);
                    seen.receiver = Some(
                        agent_worker_transaction::fence_startup_receiver(
                            self,
                            &row.agent.id,
                            member,
                            receiver_epoch,
                            session,
                        )
                        .await?,
                    );
                }
                ClaimStep::PinParents(hierarchy) => {
                    seen.parents_pinned = Some(
                        agent_worker_transaction::pin_startup_hierarchy(self, hierarchy, session)
                            .await?,
                    );
                }
                ClaimStep::PinClaim(row) => {
                    let lease = row.document.get_document("op_lease").map_err(invalid)?;
                    let pinned = self
                        .pin_startup_claim(
                            &row.agent,
                            row.lease.op_fence,
                            lease,
                            predicate.clone(),
                            session,
                        )
                        .await?;
                    seen.claim_pinned = Some(pinned == TransitionOutcome::Applied);
                }
                ClaimStep::ChangeLease(row) => {
                    let epoch = crate::store::sandbox_mongo::record_bson(&receiver_epoch)
                        .map_err(invalid)?;
                    fields.insert("startup_receiver_epoch", epoch);
                    seen.lease = Some(claimed_startup_lease(
                        row.lease.clone(),
                        seen.custody,
                        member,
                        row.now_ms,
                    )?);
                }
                ClaimStep::ReadPark((), row, hierarchy, lease) => {
                    use agent_inspection_park::{ClaimPark, CLAIM_PROOF, FIELD};
                    let proof = match agent_inspection_park::for_claim(
                        self,
                        &row.document,
                        &row.agent,
                        &hierarchy.sandbox,
                        lease,
                        session,
                    )
                    .await
                    .map_err(invalid)?
                    {
                        ClaimPark::Hold => {
                            seen.past_park = Some(false);
                            continue;
                        }
                        ClaimPark::Proceed => Bson::Null,
                        ClaimPark::Retry(marker) => {
                            let id = marker.get_str("id").map_err(invalid)?;
                            let binding = marker.get_document("binding").map_err(invalid)?;
                            let proof = doc! {"id": id, "binding": binding};
                            fields.insert(FIELD, marker);
                            Bson::Document(proof)
                        }
                    };
                    fields.insert(CLAIM_PROOF, proof);
                    seen.past_park = Some(true);
                }
                ClaimStep::NameOwner(row) => {
                    self.agent_work_owner_fields(&row.agent.id, &mut fields)
                        .map_err(invalid)?;
                    seen.owner_named = true;
                }
                ClaimStep::AssignMember(row, lease) => {
                    fields.insert("op_lease.owner_member", &lease.owner_member);
                    fields.insert("op_lease.lease_until_ms", lease.lease_until_ms);
                    fields.insert("op_lease.deadline_at_ms", lease.deadline_at_ms);
                    let updated = guarded_update!(
                        &self.agents,
                        session,
                        row.agent.id.as_str(),
                        lease.op_fence,
                        "starting",
                        doc! {"$set": &fields},
                    )
                    .await?;
                    seen.written = Some(updated == TransitionOutcome::Applied);
                }
                ClaimStep::ReplaceLease(row, lease) => {
                    let next = mongodb::bson::serialize_to_document(lease).map_err(invalid)?;
                    let updated = preempt_with_fence(
                        &self.agents,
                        session,
                        row.agent.id.as_str(),
                        next,
                        doc! {"$set": &fields},
                    )
                    .await?;
                    seen.written = Some(
                        updated
                            == (PreemptionOutcome::Applied {
                                fence: lease.op_fence,
                            }),
                    );
                }
                ClaimStep::Claimed(row, hierarchy, first, lease) => {
                    let startup_open_payload = row
                        .document
                        .get("startup_open_payload")
                        .cloned()
                        .map(mongodb::bson::deserialize_from_bson)
                        .transpose()
                        .map_err(invalid)?;
                    let mut agent = row.agent.clone();
                    agent.hydrate_operation_lease(Some(lease.clone()));
                    return Ok(Some(AgentStartupClaim {
                        lease: lease.clone(),
                        receiver_epoch,
                        agent,
                        sandbox: hierarchy.sandbox.clone(),
                        sandbox_fence: hierarchy.sandbox_fence,
                        workspace: hierarchy.workspace.clone(),
                        workspace_fence: hierarchy.workspace_fence,
                        worktree: hierarchy.worktree.clone(),
                        first_command: first.receipt.clone(),
                        first_command_hold: first.hold.clone(),
                        startup_open_payload,
                    }));
                }
                ClaimStep::Refused => return Ok(None),
            }
        }
    }

    // formal: blocked — Count the claim under the observed fence, status, revision and lease. | BSON and MongoDB session | startup_pin supplies the exact compare and increment fields. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
    pub(in crate::store) async fn pin_startup_claim(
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
            &self.agents,
            session,
            pin.agent,
            pin.fence,
            pin.status,
            doc! {"$and": [
                predicate,
                doc! {"revision": pin.revision, "op_lease": pin.lease},
            ]},
            doc! {"$inc": {"agent_startup_claim_revision": pin.counted}},
        )
        .await
    }
}

// formal: blocked — Decode the due Agent, database clock and lease in their original order. | BSON deserialization | The result is the typed observation consumed by claim_access and claim_step. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
fn decode_startup_row(document: Document) -> Result<StartupRow, GuardedWriteError> {
    let agent = agents::read_agent(&document).map_err(invalid)?;
    let now_ms = document
        .get_datetime("claim_time")
        .map_err(invalid)?
        .timestamp_millis();
    let lease = mongodb::bson::deserialize_from_document(
        document.get_document("op_lease").map_err(invalid)?.clone(),
    )
    .map_err(invalid)?;
    Ok(StartupRow {
        document,
        agent,
        lease,
        now_ms,
    })
}

// formal: blocked — Render the proved due terms and revision as the Mongo claim filter. | BSON date expression and checked signed storage | due_terms binds the candidate, members and both time bounds. The aggregate and pin reuse this filter. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
fn startup_due_filter(asked: &AskedClaim<'_>) -> Result<Document, GuardedWriteError> {
    let terms = due_terms(asked, agents::STARTUP_UNCLAIMED);
    let ready_at = doc! {"$dateFromString": {
        "dateString": "$work_ready_at", "onError": null, "onNull": null,
    }};
    let mut predicate = doc! {
        "_id": terms.agent,
        "sandbox_id": terms.sandbox,
        "shard_id": {"$eq": i32::from(terms.shard),
            "$in": terms.served.iter().copied().map(i32::from).collect::<Vec<_>>()},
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

// formal: core — Use the selected claim custody to renew, take over, or assign the admitted lease. | cma_core_store::operation_rules::startup_claim_rules::lease_change
fn claimed_startup_lease(
    mut admitted: ActiveOpLease,
    custody: ClaimCustody,
    holder: &str,
    now_ms: i64,
) -> Result<ActiveOpLease, GuardedWriteError> {
    let stored = UnclaimedLease {
        fence: admitted.op_fence,
        origin: admitted.originating_fence(),
        phase: admitted.phase,
        deadline_ms: admitted.deadline_at_ms,
    };
    let duration = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).map_err(invalid)?;
    let budget = i64::try_from(admitted.op_kind.hard_deadline().as_millis()).map_err(invalid)?;
    let change = lease_change(custody, &stored, now_ms, duration, budget).map_err(|refusal| {
        invalid(match refusal {
            AssignRefusal::NotAdmitted => "invalid unclaimed startup lease",
            AssignRefusal::Lease => "invalid startup custody",
            AssignRefusal::Deadline => "invalid startup deadline",
        })
    })?;
    match change {
        LeaseChange::Reacquire => admitted
            .reacquire_expired(now_ms)
            .ok_or_else(|| invalid("invalid startup custody reacquisition")),
        LeaseChange::TakeOver => admitted
            .take_over(holder.to_owned(), now_ms)
            .ok_or_else(|| invalid("invalid startup custody takeover")),
        LeaseChange::Assign {
            until_ms,
            deadline_ms,
        } => {
            admitted.lease_until_ms = until_ms;
            admitted.deadline_at_ms = deadline_ms;
            admitted.owner_member = holder.to_owned();
            Ok(admitted)
        }
    }
}

pub(super) fn guard_error(error: impl std::fmt::Display) -> AgentWorkClaimError {
    AgentWorkClaimError::with_detail(
        SandboxStoreError::Unavailable(error.to_string()),
        ClaimDetail::Read,
    )
}

fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

impl MongoSandboxStore {
    pub(super) async fn claim_agent_work_rechecking(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
        retry_revision: Option<u64>,
    ) -> Result<Option<Agent>, AgentWorkClaimError> {
        if let Some(revision) = retry_revision {
            let Some(authority) =
                layer2_core::agent_ownership::execution_authority().filter(|authority| {
                    authority.is_current() && authority.token.instance_id == holder
                })
            else {
                return Ok(None);
            };
            let Some(target) = authority
                .placement_target()
                .filter(|target| &target.agent_id == id)
            else {
                return Ok(None);
            };
            let Some(view) = self
                .sandbox_admission_routing()
                .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
            else {
                return Ok(None);
            };
            let Some(scope) = view.work_scope() else {
                return Ok(None);
            };
            if scope.member_instance_id != holder {
                return Ok(None);
            }
            let Some(now) = layer2_core::seconds_from_rfc3339(&now).and_then(|seconds| {
                SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(seconds))
            }) else {
                return Ok(None);
            };
            let candidate = ScopedCandidate {
                id: id.clone(),
                sandbox_id: target.sandbox_id.clone(),
                shard_id: layer2_core::sandbox_shard_id(target.sandbox_id.as_str()),
                placement_revision: scope.placement_revision,
            };
            return self
                .claim_in(&scope, &candidate, now, Some(revision))
                .await
                .map(|claim| claim.map(|claim| claim.agent));
        }
        for _ in 0..TRANSACTION_ATTEMPTS {
            let Some(row) = self
                .agents
                .find_one(doc! {"_id": id.as_str()})
                .await
                .map_err(|error| {
                    AgentWorkClaimError::with_detail(
                        SandboxStoreError::Unavailable(error.to_string()),
                        ClaimDetail::Read,
                    )
                })?
            else {
                return Ok(None);
            };
            if stored_start_agent_lease(&row)? {
                return Ok(None);
            }
            if agent_inspection_park::has_marker(&row) && self.agent_inspection_parked(id).await? {
                return Ok(None);
            }
            let mut agent = agents::read_agent(&row)?;
            if agent_worker_transaction::pending_adoption::witness::blocks_claim(self, &row, &agent)
                .map_err(|error| {
                    AgentWorkClaimError::with_detail(error, ClaimDetail::PublicationCustody)
                })?
            {
                let retired =
                    agent_worker_transaction::pending_adoption::retirement::retire_expired(
                        self, &row, &agent, &now,
                    )
                    .await
                    .map_err(|error| {
                        AgentWorkClaimError::with_detail(error, ClaimDetail::PublicationCustody)
                    })?;
                if retired && self.segment_adoption_enabled {
                    continue;
                }
                return Ok(None);
            }
            if self.ownership_retry_hints_active() {
                use crate::sandbox::ownership_retry_hint::{AdvisoryDecision, OwnershipRetryHints};
                if self.preflight(id).await == AdvisoryDecision::Hold {
                    return Ok(None);
                }
            }
            self.recover_agent_work_owner(&mut agent)
                .await
                .map_err(|error| AgentWorkClaimError::with_detail(error, ClaimDetail::Read))?;
            if agent
                .work
                .lease
                .as_ref()
                .is_some_and(|lease| lease.expires_at > now)
            {
                return Ok(None);
            }
            match agent_failure_pacing::decision(self, &row, &agent, &now)
                .await
                .map_err(|error| AgentWorkClaimError::with_detail(error, ClaimDetail::Read))?
            {
                agent_failure_pacing::Decision::Hold => return Ok(None),
                agent_failure_pacing::Decision::Wake => {
                    agent.work.ready_at = now.clone();
                }
                agent_failure_pacing::Decision::Ordinary => {}
            }
            if agent.status != AgentStatus::Ready
                || agent.requested_stop_reason.is_some()
                || !agent.work.skill_is_due(&now)
            {
                return Ok(None);
            }
            let expected = agent.revision;
            agent
                .work
                .claim_skill(holder.to_string(), &now, lease_expires_at.clone())
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            agent.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
            match persist_observed(self, expected, Box::new(agent.clone())).await {
                Ok(true) => return Ok(Some(agent)),
                Ok(false) => return Ok(None),
                Err(error) if matches!(error.store_error, SandboxStoreError::Conflict) => {
                    tokio::task::yield_now().await
                }
                Err(error) => return Err(error),
            }
        }
        Err(SandboxStoreError::Conflict.into())
    }
}

#[cfg(test)]
mod tests;

// formal: no decision — Decode the legacy lease and kind through cma_core_store::stored_value::rules::readable, preserving the original StartAgent exclusion.
fn stored_start_agent_lease(row: &Document) -> Result<bool, SandboxStoreError> {
    use cma_core_store::stored_value::{document, readable, text, StoredNull};

    let null = StoredNull::IsMalformed;
    let corrupt = |field| SandboxStoreError::Corrupt(format!("Invalid Agent work claim {field}"));
    let lease = readable(
        document(row.get("op_lease"), StoredNull::IsAbsent),
        corrupt("op_lease"),
    )?;
    let kind = readable(
        text(lease.and_then(|lease| lease.get("op_kind")), null),
        corrupt("op_lease.op_kind"),
    )?;
    Ok(kind == Some("start_agent"))
}

#[cfg(test)]
#[test]
fn a_malformed_start_agent_lease_cannot_bypass_legacy_claim_exclusion() {
    for row in [
        doc! {"op_lease": "invalid"},
        doc! {"op_lease": {"op_kind": 4_i32}},
    ] {
        assert!(matches!(
            stored_start_agent_lease(&row),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    assert!(!stored_start_agent_lease(&doc! {}).unwrap());
    assert!(!stored_start_agent_lease(&doc! {"op_lease": Bson::Null}).unwrap());
    assert!(!stored_start_agent_lease(&doc! {"op_lease": {"op_fence": 3_i64}}).unwrap());
    assert!(stored_start_agent_lease(&doc! {"op_lease": {"op_kind": "start_agent"}}).unwrap());
}
