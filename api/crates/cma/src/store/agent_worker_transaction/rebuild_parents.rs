//! Serialize a rebuilt publication against its freshly verified parent revisions.
use super::prepared_open_ready::StartupHierarchy;
use super::startup_transaction::{self, Outcome};
use super::*;
use cma_am_mongo_primitives::guarded::{
    check_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use cma_core_store::operation_rules::startup_custody_rules::{
    hold_step, receiver_step, HoldFacts, HoldStep, ReceiverStep,
};
use layer2_core::sandbox::lifecycle::startup_custody::{
    same_lease, same_start, startup_custody as decide_startup_custody, CustodyRequest,
    StartupCustody,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentWorkPublicationLineage};
use layer2_core::sandbox::AgentLogKind;

// formal: blocked — Read or renew startup custody and settle the exact unanswered renewal. | MongoDB writer and majority read | hold_step orders the transaction. unknown_startup_step accepts only the live renewal postimage and current receiver. | store::agent_worker_transaction::prepared_open_ready_tests::startup_claim_fence::startup_claim_and_renewal_reconcile_exact_lost_acknowledgements
pub(in crate::store) async fn startup_custody(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    renew: Option<&ActiveOpLease>,
    recovery: bool,
) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
    if claim.lease.op_kind != MajorOpKind::StartAgent
        || (!recovery && claim.lease.phase != OpExecPhase::Executing)
    {
        return Ok(None);
    }
    let deadline = startup_transaction::cutoff((!recovery).then_some(claim.lease.deadline_at_ms));
    let result = startup_transaction::run(
        store,
        &claim.lease.owner_member,
        "startup_custody",
        deadline,
        &(store, claim, renew, recovery),
        |&(store, claim, renew, recovery), scope| {
            Box::pin(async move {
                let lease =
                    read_or_renew_startup(store, claim, renew, recovery, scope.release()).await?;
                let commit = lease.is_some() && renew.is_some();
                Ok((lease, commit))
            })
        },
    )
    .await?;
    match result.outcome {
        Outcome::Settled(lease) => Ok(lease),
        Outcome::Deadline => Err(startup_transaction::deadline_error()),
        Outcome::Exhausted(error) => Err(startup_transaction::driver_error(error)),
        Outcome::Unknown(lease, error) => {
            let written = lease.as_ref().map(|lease| (claim, lease));
            if startup_transaction::confirm_unknown_startup(
                store,
                written,
                result.operation_time,
                startup_transaction::unavailable,
            )
            .await?
            {
                Ok(lease)
            } else {
                Err(startup_transaction::unavailable(error))
            }
        }
    }
}

struct HeldStartupRow {
    document: Document,
    agent: Agent,
    lease: ActiveOpLease,
}

struct StartupCustodySeen {
    fence: Option<bool>,
    claim: Option<Option<HeldStartupRow>>,
    parents: Option<Option<StartupHierarchy>>,
    receiver: Option<bool>,
    incumbent: Option<bool>,
    parents_pinned: Option<bool>,
    lease: Option<Option<ActiveOpLease>>,
    claim_pinned: Option<bool>,
    written: Option<bool>,
}

impl StartupCustodySeen {
    // formal: no decision — Store each custody observation when the transaction makes it.
    fn new() -> Self {
        Self {
            fence: None,
            claim: None,
            parents: None,
            receiver: None,
            incumbent: None,
            parents_pinned: None,
            lease: None,
            claim_pinned: None,
            written: None,
        }
    }

    // formal: no decision — Borrow the same custody observations for the next step.
    fn facts(&self) -> HoldFacts<'_, HeldStartupRow, StartupHierarchy, ActiveOpLease> {
        HoldFacts {
            fence: self.fence,
            claim: self.claim.as_ref().map(Option::as_ref),
            parents: self.parents.as_ref().map(Option::as_ref),
            receiver: self.receiver,
            incumbent: self.incumbent,
            parents_pinned: self.parents_pinned,
            lease: self.lease.as_ref().map(Option::as_ref),
            claim_pinned: self.claim_pinned,
            written: self.written,
        }
    }
}

// formal: blocked — Read or renew the claimed startup under its current receiver and parents. | MongoDB session and matched writes | hold_step orders the fence, exact claim and parents, receiver, and incumbent-only renewal using the transaction results. | store::agent_worker_transaction::prepared_open_ready_tests::startup_permit_timeout::startup_permit_timeout_preserves_live_fence_for_ready
async fn read_or_renew_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    renew: Option<&ActiveOpLease>,
    recovery: bool,
    session: &mut mongodb::ClientSession,
) -> Result<Option<ActiveOpLease>, GuardedWriteError> {
    let id = claim.agent.id.as_str();
    let mut seen = StartupCustodySeen::new();
    loop {
        match hold_step(&seen.facts()) {
            HoldStep::CheckFence => {
                let fence = check_fence(&store.agents, session, id, claim.lease.op_fence).await?;
                seen.fence = Some(fence == FenceCheck::Current);
            }
            HoldStep::ReadClaim => {
                seen.claim = Some(read_startup_custody_row(store, claim, recovery, session).await?);
            }
            HoldStep::ReadParents(row) => {
                let hierarchy =
                    super::prepared_open_ready::startup_hierarchy(store, &row.agent, session)
                        .await?;
                seen.parents = Some(hierarchy.filter(|hierarchy| {
                    super::prepared_open_ready::same_startup_parents(hierarchy, claim)
                        && hierarchy.worktree == claim.worktree
                }));
            }
            HoldStep::FenceReceiver(row) => {
                let served = fence_startup_receiver(
                    store,
                    &row.agent.id,
                    &row.lease.owner_member,
                    claim.receiver_epoch,
                    session,
                )
                .await?;
                if served {
                    seen.incumbent = renew.map(|incumbent| same_lease(incumbent, &row.lease));
                }
                seen.receiver = Some(served);
            }
            HoldStep::PinParents(hierarchy) => {
                seen.parents_pinned = Some(
                    super::prepared_open_ready::pin_startup_hierarchy(store, hierarchy, session)
                        .await?,
                );
            }
            HoldStep::JudgeLease(row) => {
                let next = match renew {
                    None => Some(row.lease.clone()),
                    Some(incumbent) => {
                        let now = row
                            .document
                            .get_datetime("custody_time")
                            .map_err(invalid_startup_custody)?
                            .timestamp_millis();
                        match decide_startup_custody(
                            &claim.lease,
                            Some(&row.lease),
                            CustodyRequest::Renew(incumbent),
                            now,
                        ) {
                            StartupCustody::Renewed(lease) => Some(lease),
                            _ => None,
                        }
                    }
                };
                seen.lease = Some(next);
            }
            HoldStep::PinClaim(row) => {
                let pinned = store
                    .agents
                    .update_one(
                        super::prepared_open_ready::startup_write_filter(&row.document, claim)?,
                        doc! {"$inc": {"agent_startup_claim_revision": 1_i64}},
                    )
                    .session(&mut *session)
                    .await?;
                seen.claim_pinned = Some(pinned.matched_count == 1);
            }
            HoldStep::WriteLease(lease) => {
                let updated = guarded_update!(
                    &store.agents,
                    session,
                    id,
                    lease.op_fence,
                    "starting",
                    doc! {"$set": {"op_lease.lease_until_ms": lease.lease_until_ms}},
                )
                .await?;
                seen.written = Some(updated == TransitionOutcome::Applied);
            }
            HoldStep::Held(lease) | HoldStep::Renewed(lease) => return Ok(Some(lease.clone())),
            HoldStep::Refused => return Ok(None),
        }
    }
}

// formal: blocked — Read the claimed row using MongoDB's clock and decode the same lease and receiver epoch. | BSON and the session aggregate | Recovery uses the lease end alone. Ordinary custody adds the numbered deadline. The exact row supplies the subsequent hold decision. | store::agent_worker_transaction::prepared_open_ready_tests::startup_permit_timeout::startup_permit_timeout_preserves_live_fence_for_ready
async fn read_startup_custody_row(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    recovery: bool,
    session: &mut mongodb::ClientSession,
) -> Result<Option<HeldStartupRow>, GuardedWriteError> {
    use futures_util::TryStreamExt as _;

    let id = claim.agent.id.as_str();
    let mut custody = vec![doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]}];
    if !recovery {
        custody.push(doc! {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]});
    }
    let mut cursor = store.agents.aggregate([
        doc! {"$match": {
            "_id": id, "status": "starting", "owner": claim.agent.owner.as_str(),
            "sandbox_id": claim.sandbox.id.as_str(), "workspace_id": claim.workspace.id.as_str(),
            "worktree_id": claim.worktree.id.as_str(),
            "op_lease.op_id": &claim.lease.op_id, "op_lease.owner_member": &claim.lease.owner_member,
            "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid_startup_custody)?,
            "$expr": {"$and": custody},
        }},
        doc! {"$set": {"custody_time": "$$NOW"}},
    ]).session(&mut *session).await?;
    let Some(document) = cursor.stream(session).try_next().await? else {
        return Ok(None);
    };
    let agent = read_agent(&document).map_err(invalid_startup_custody)?;
    if !crate::store::agent_log_segments::startup_failure::matches_startup_record(
        &document, &agent, claim,
    )
    .map_err(invalid_startup_custody)?
    {
        return Ok(None);
    }
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        document
            .get_document("op_lease")
            .map_err(invalid_startup_custody)?
            .clone(),
    )
    .map_err(invalid_startup_custody)?;
    if !same_start(&claim.lease, &lease)
        || document.get("startup_receiver_epoch")
            != Some(&record_bson(&claim.receiver_epoch).map_err(invalid_startup_custody)?)
    {
        return Ok(None);
    }
    Ok(Some(HeldStartupRow {
        document,
        agent,
        lease,
    }))
}

// formal: blocked — Fence the named receiver and resample authority after an applied fence. | MongoDB session and task-local receiver | receiver_step gives the unowned answer, the guarded write, the resample and final answer in order. | store::agent_worker_transaction::prepared_open_ready_tests::startup_permit_timeout::startup_permit_timeout_preserves_live_fence_for_ready
pub(in crate::store) async fn fence_startup_receiver(
    store: &MongoSandboxStore,
    agent: &layer2_core::AgentId,
    member: &str,
    epoch: Option<u64>,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    use crate::store::agent_ownership::FenceError;
    use layer2_core::agent_ownership::{execution_authority, PROTOCOL_VERSION};

    let ownership = store.agent_ownership.as_ref();
    let authority = ownership.and_then(|_| execution_authority());
    let named = authority.as_ref().map_or(epoch.is_none(), |authority| {
        let token = &authority.token;
        authority.is_current()
            && &token.agent_id == agent
            && token.instance_id == member
            && Some(token.epoch) == epoch
            && token.protocol == PROTOCOL_VERSION
    });
    let mut fenced = None;
    let mut still_served = None;
    loop {
        match receiver_step(ownership, authority.as_ref(), named, fenced, still_served) {
            ReceiverStep::FenceOwner(ownership, authority) => {
                let result = ownership
                    .fence_transaction_typed(&authority.token, session)
                    .await;
                fenced = Some(match result {
                    Ok(()) => true,
                    Err(FenceError::Domain(SandboxStoreError::Conflict)) => false,
                    Err(FenceError::Domain(error)) => return Err(invalid_startup_custody(error)),
                    Err(FenceError::Driver(error)) => return Err(error.into()),
                });
            }
            ReceiverStep::AskAgain(authority) => still_served = Some(authority.is_current()),
            ReceiverStep::Answer(answer) => return Ok(answer),
        }
    }
}

fn invalid_startup_custody(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

pub(super) async fn fence(
    store: &MongoSandboxStore,
    agent: &Agent,
    tree: &Worktree,
    mutation: &AgentWorkMutation,
    parents: &AgentWorkPublicationParents,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let owner = Bson::String(agent.owner.as_str().to_owned());
    let workspace_owner = match parents.lineage {
        AgentWorkPublicationLineage::Authorized => owner.clone(),
        AgentWorkPublicationLineage::Rejected { workspace_foreign } => {
            if agent.status != AgentStatus::Starting
                || mutation.agent.status != AgentStatus::Failed
                || !numbered_publication(agent, mutation, MajorOpKind::StartAgent)
                || !agent.work.cleanup_debt.is_empty()
                || !matches!(
                    mutation.agent_logs.as_slice(),
                    [AgentLogKind::InitialPreparationFailed { failure, .. }]
                        if failure.class == "agent_lineage_invalid"
                            && mutation.agent.failure.as_ref() == Some(failure)
                )
            {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            if workspace_foreign {
                Bson::Document(doc! {"$type": "string", "$ne": agent.owner.as_str()})
            } else {
                owner.clone()
            }
        }
    };
    let refresh_workspace_wait = parents.lineage == AgentWorkPublicationLineage::Authorized
        && tree.base_commit.is_empty()
        && agent.has_no_runtime_effects()
        && (binds_workspace(agent, tree, mutation)
            || persistence::is_effect_free_workspace_wait_requeue(agent, mutation));
    let refresh_restart_ready = agent.status == AgentStatus::Restarting
        && numbered_publication(agent, mutation, MajorOpKind::RestartAgent)
        && mutation.agent.status == AgentStatus::Ready
        && parents.lineage == AgentWorkPublicationLineage::Authorized;
    for (collection, id, revision, owner, refresh) in [
        (
            &store.sandboxes,
            agent.sandbox_id.as_str(),
            parents.sandbox_revision,
            owner.clone(),
            refresh_workspace_wait || refresh_restart_ready,
        ),
        (
            &store.workspaces,
            agent.workspace_id.as_str(),
            parents.workspace_revision,
            workspace_owner,
            refresh_workspace_wait || refresh_restart_ready,
        ),
        (
            &store.worktrees,
            agent.worktree_id.as_str(),
            parents.worktree_revision,
            owner,
            false,
        ),
    ] {
        let revision = signed(revision, "publication parent revision")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
        let filter = doc! {
            "_id": id, "owner": owner,
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": revision,
            "channel_reuse_cleanup_execution": { "$exists": false },
            "owned_workspace_cleanup_admission_v1": { "$exists": false },
        };
        let mut filter = if publishes_stop(agent, mutation) {
            crate::store::work_schema::for_collection(collection, filter)
        } else {
            filter
        };
        let result = scope
            .update_one(
                collection,
                filter.clone(),
                doc! { "$inc": { "runtime_writer_claim_fence": 1_i64 } },
            )
            .await
            .map_err(ApplyError::Driver)?;
        if result.matched_count != 1 {
            if refresh {
                // Only a newer revision under the same other guards permits a
                // rebuild. The worker must still revalidate parent compatibility.
                filter.insert("revision", doc! { "$gt": revision });
                if scope
                    .find_projected(collection, filter, doc! { "_id": 1 })
                    .await
                    .map_err(ApplyError::Driver)?
                    .is_some()
                {
                    return Err(ApplyError::StaleProposal);
                }
            }
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(())
}

// Allocate these parent reads and fences only for the selected validation.
// The publication may otherwise retain both branches while scanning history.
#[inline(never)]
pub(super) fn fence_workspace_binding<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    mutation: &'a AgentWorkMutation,
    session: &'a mut mongodb::ClientSession,
) -> impl std::future::Future<Output = Result<(), ApplyError>> + Send + 'a {
    Box::pin(async move {
        let sandbox = store
            .sandboxes
            .find_one(doc! {"_id": current.sandbox_id.as_str()})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .as_ref()
            .map(crate::store::sandboxes::read_sandbox)
            .transpose()
            .map_err(ApplyError::Domain)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let workspace = store
            .workspaces
            .find_one(doc! {"_id": current.workspace_id.as_str()})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .as_ref()
            .map(crate::store::workspaces::read_workspace)
            .transpose()
            .map_err(ApplyError::Domain)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        layer2_core::sandbox::store::validate_agent_workspace_binding(
            current, mutation, &sandbox, &workspace,
        )
        .map_err(ApplyError::Domain)?;
        for (collection, id, revision) in [
            (&store.sandboxes, sandbox.id.as_str(), sandbox.revision),
            (&store.workspaces, workspace.id.as_str(), workspace.revision),
        ] {
            let written = collection.update_one(crate::store::work_schema::for_collection(collection, doc! {"_id": id,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "revision": signed(revision, "bootstrap parent revision").map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                "owned_workspace_cleanup_admission_v1": {"$exists": false},
                "channel_reuse_cleanup_execution": {"$exists": false}}),
                doc! {"$inc": {"agent_bootstrap_binding_fence": 1_i64}})
                .session(&mut *session).await.map_err(ApplyError::Driver)?;
            if written.matched_count != 1 {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        }
        Ok(())
    })
}
