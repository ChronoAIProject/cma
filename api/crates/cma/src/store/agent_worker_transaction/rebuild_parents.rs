//! Serialize a rebuilt publication against its freshly verified parent revisions.
use super::startup_transaction::{self, Outcome};
use super::*;
use cma_core_store::agent_worker_transaction::{
    startup_custody::{
        rules::{custody_clock, CustodyClock},
        starting_postimage, StartupReads,
    },
    startup_parents::{self, rules::NamedReceiver, FenceOwner},
};
use cma_core_store::guarded::GuardedWriteError;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentWorkPublicationLineage};
use layer2_core::sandbox::AgentLogKind;

pub(in crate::store) async fn startup_custody(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    renew: Option<&ActiveOpLease>,
    recovery: bool,
) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
    let Some(clock) = custody_clock(claim.lease.op_kind, claim.lease.phase, recovery) else {
        return Ok(None);
    };
    let deadline = startup_transaction::cutoff(
        matches!(clock, CustodyClock::UntilDeadline).then_some(claim.lease.deadline_at_ms),
    );
    let core = store.core();
    let reads = StartupReads {
        read_agent,
        read_sandbox: crate::store::sandboxes::read_sandbox,
        same_record: crate::store::agent_log_segments::startup_failure::matches_startup_record,
        fence_owner: owner_fence(store),
    };
    let result = startup_transaction::run(
        store,
        &claim.lease.owner_member,
        "startup_custody",
        deadline,
        &(store, core, &reads, claim, renew, clock),
        |&(store, core, reads, claim, renew, clock), scope| {
            Box::pin(async move {
                let read = (store, reads);
                let lease = core
                    .read_or_renew_startup(read, claim, renew, clock, scope.release())
                    .await?;
                let commit = lease.is_some() && renew.is_some();
                Ok((lease, commit))
            })
        },
    )
    .await?;
    match result {
        Outcome::Settled(lease) => Ok(lease),
        Outcome::Deadline => Err(startup_transaction::deadline_error()),
        Outcome::Exhausted(error) => Err(startup_transaction::driver_error(error)),
        Outcome::Unknown(Some(lease), error) => {
            // Match the postimage of the original renewal, including its receiver epoch.
            let filter =
                starting_postimage(claim, &lease).map_err(startup_transaction::unavailable)?;
            let owned = store.agent_ownership.is_some();
            if core.confirm_starting_lease(filter, owned).await? {
                Ok(Some(lease))
            } else {
                Err(startup_transaction::unavailable(error))
            }
        }
        Outcome::Unknown(None, error) => Err(startup_transaction::unavailable(error)),
    }
}

/// How a transaction fences the owner of an Agent, while every Agent belongs to one instance.
pub(in crate::store) fn owner_fence(
    store: &MongoSandboxStore,
) -> Option<FenceOwner<MongoSandboxStore>> {
    let fence: FenceOwner<MongoSandboxStore> =
        |store, token, session| Box::pin(fence_owner(store, token, session));
    store.agent_ownership.is_some().then_some(fence)
}

pub(in crate::store) async fn fence_startup_receiver(
    store: &MongoSandboxStore,
    agent: &layer2_core::AgentId,
    member: &str,
    epoch: Option<u64>,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    let asked = NamedReceiver {
        agent: agent.as_str(),
        member,
        epoch,
    };
    startup_parents::fence_startup_receiver(store, owner_fence(store), asked, session).await
}

/// Write the owner row of this token, and answer whether it still names the token.
async fn fence_owner(
    store: &MongoSandboxStore,
    token: &layer2_core::agent_ownership::OwnershipToken,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    use crate::store::agent_ownership::FenceError;
    let Some(ownership) = &store.agent_ownership else {
        return Ok(false);
    };
    match ownership.fence_transaction_typed(token, session).await {
        Ok(()) => Ok(true),
        Err(FenceError::Domain(SandboxStoreError::Conflict)) => Ok(false),
        Err(FenceError::Domain(error)) => Err(invalid_startup_custody(error)),
        Err(FenceError::Driver(error)) => Err(error.into()),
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
