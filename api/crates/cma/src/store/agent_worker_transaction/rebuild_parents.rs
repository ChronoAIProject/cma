//! Serialize a rebuilt publication against its freshly verified parent revisions.
use super::*;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    check_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentWorkPublicationLineage};
use layer2_core::sandbox::AgentLogKind;

pub(in crate::store) async fn startup_custody(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    renew: Option<&ActiveOpLease>,
) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    super::super::sandbox_mongo::start_transaction(&mut session)
        .await
        .map_err(unavailable)?;
    let result = read_or_renew_startup(store, claim, renew, &mut session).await;
    let lease = match result {
        Ok(Some(lease)) if renew.is_some() => lease,
        result => {
            session.abort_guarded().await.map_err(unavailable)?;
            return result.map_err(|error| match error {
                GuardedWriteError::Mongo(error) => unavailable(error),
                GuardedWriteError::Invalid(error) => SandboxStoreError::Corrupt(error),
            });
        }
    };
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(Some(lease)),
        CommitOutcome::Retry(_) => Ok(None),
        CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => Err(unavailable(error)),
    }
}

async fn read_or_renew_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    renew: Option<&ActiveOpLease>,
    session: &mut mongodb::ClientSession,
) -> Result<Option<ActiveOpLease>, GuardedWriteError> {
    use futures_util::TryStreamExt as _;
    let id = claim.agent.id.as_str();
    if check_fence(&store.agents, session, id, claim.lease.op_fence).await? != FenceCheck::Current {
        return Ok(None);
    }
    let mut cursor = store.agents.aggregate([
        doc! {"$match": {
            "_id": id, "status": "starting", "owner": claim.agent.owner.as_str(),
            "sandbox_id": claim.sandbox.id.as_str(), "workspace_id": claim.workspace.id.as_str(),
            "worktree_id": claim.worktree.id.as_str(),
            "op_lease.op_id": &claim.lease.op_id, "op_lease.owner_member": &claim.lease.owner_member,
            "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid_startup_custody)?,
            "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        }},
        doc! {"$set": {"custody_time": "$$NOW"}},
    ]).session(&mut *session).await?;
    let Some(row) = cursor.stream(session).try_next().await? else {
        return Ok(None);
    };
    let current = read_agent(&row).map_err(invalid_startup_custody)?;
    if current != claim.agent {
        return Ok(None);
    }
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        row.get_document("op_lease")
            .map_err(invalid_startup_custody)?
            .clone(),
    )
    .map_err(invalid_startup_custody)?;
    if lease.op_kind != claim.lease.op_kind
        || lease.phase != claim.lease.phase
        || lease.deadline_at_ms != claim.lease.deadline_at_ms
    {
        return Ok(None);
    }
    let Some(hierarchy) =
        super::prepared_open_ready::startup_hierarchy(store, &current, session).await?
    else {
        return Ok(None);
    };
    if hierarchy.sandbox_fence != claim.sandbox_fence
        || hierarchy.workspace_fence != claim.workspace_fence
        || hierarchy.sandbox.created_at != claim.sandbox.created_at
        || hierarchy.sandbox.runtime != claim.sandbox.runtime
        || hierarchy.sandbox.lifecycle.runtime_generation_high_water
            != claim.sandbox.lifecycle.runtime_generation_high_water
        || hierarchy.workspace.created_at != claim.workspace.created_at
        || hierarchy.workspace.resolved_commit != claim.workspace.resolved_commit
        || hierarchy.worktree != claim.worktree
    {
        return Ok(None);
    }
    if !fence_startup_receiver(
        store,
        &current.id,
        &lease.owner_member,
        claim.receiver_epoch,
        session,
    )
    .await?
    {
        return Ok(None);
    }
    let Some(incumbent) = renew else {
        return Ok(Some(lease));
    };
    if incumbent != &lease {
        return Ok(None);
    }
    if !super::prepared_open_ready::pin_startup_hierarchy(store, &hierarchy, session).await? {
        return Ok(None);
    }
    let now = row
        .get_datetime("custody_time")
        .map_err(invalid_startup_custody)?
        .timestamp_millis();
    let Some(lease) = lease.renew(now) else {
        return Ok(None);
    };
    let pinned = store
        .agents
        .update_one(
            doc! {
                "_id": id,
                "status": "starting",
                "op_lease": row.get_document("op_lease").map_err(invalid_startup_custody)?,
                "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            },
            doc! {"$inc": {"agent_startup_claim_revision": 1_i64}},
        )
        .session(&mut *session)
        .await?;
    if pinned.matched_count != 1 {
        return Ok(None);
    }
    let updated = guarded_update!(
        &store.agents,
        session,
        id,
        lease.op_fence,
        "starting",
        doc! {"$set": {"op_lease.lease_until_ms": lease.lease_until_ms}},
    )
    .await?;
    Ok((updated == TransitionOutcome::Applied).then_some(lease))
}

pub(in crate::store) async fn fence_startup_receiver(
    store: &MongoSandboxStore,
    agent: &layer2_core::AgentId,
    member: &str,
    epoch: Option<u64>,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    use layer2_core::agent_ownership::{execution_authority, PROTOCOL_VERSION};
    let Some(ownership) = &store.agent_ownership else {
        return Ok(epoch.is_none());
    };
    let Some(authority) = execution_authority().filter(|authority| {
        let token = &authority.token;
        authority.is_current()
            && &token.agent_id == agent
            && token.instance_id == member
            && Some(token.epoch) == epoch
            && token.protocol == PROTOCOL_VERSION
    }) else {
        return Ok(false);
    };
    match ownership
        .fence_transaction_typed(&authority.token, session)
        .await
    {
        Ok(()) => Ok(authority.is_current()),
        Err(crate::store::agent_ownership::FenceError::Domain(SandboxStoreError::Conflict)) => {
            Ok(false)
        }
        Err(crate::store::agent_ownership::FenceError::Domain(error)) => {
            Err(invalid_startup_custody(error))
        }
        Err(crate::store::agent_ownership::FenceError::Driver(error)) => Err(error.into()),
    }
}

fn invalid_startup_custody(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

pub(super) async fn fence(
    store: &MongoSandboxStore,
    agent: &Agent,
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
                || agent
                    .work
                    .cleanup_debt
                    .iter()
                    .any(|debt| debt.step == agent.work.step)
                || !matches!(mutation.agent_logs.as_slice(),
                    [AgentLogKind::WorkStepFailed { step, failure }]
                    if *step == agent.work.step && failure.class == "agent_lineage_invalid")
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
    let refresh_workspace_wait = agent.work.step == AgentWorkStep::WaitForWorkspace
        && agent.has_no_runtime_effects()
        && parents.lineage == AgentWorkPublicationLineage::Authorized
        && (mutation.agent.work.step == AgentWorkStep::AddWorktree
            || persistence::is_effect_free_workspace_wait_requeue(mutation));
    let refresh_restart_ready = agent.work.step == AgentWorkStep::RestartConversation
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
        let mut filter = if agent.work.step == AgentWorkStep::CloseProcess
            && mutation.agent.work.step == AgentWorkStep::PublishStopped
        {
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
