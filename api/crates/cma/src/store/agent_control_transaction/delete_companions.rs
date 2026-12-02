//! Complete the sibling writes in the caller's Delete publication transaction.

use super::*;
use crate::store::{
    workspace_removal::{IncarnationPath, TombstoneParent},
    worktrees::worktree_replacement_fields,
};
use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
use layer2_core::sandbox::{
    agent_capacity_recovery::state::OriginalOpenReceipt, store::AgentStartupReady,
    SandboxEventKind, Worktree,
};
use layer3_adapter::wire::v4::{MutationProvenance, OpenAgentCompletePayload};

pub(super) fn offline_paths(
    snapshot: &ControlSnapshot,
    worktree_key: Option<&str>,
) -> Result<Vec<IncarnationPath>, SandboxStoreError> {
    let slot = snapshot.agent.id.as_str();
    if slot.is_empty() || slot.contains('/') || matches!(slot, "." | "..") {
        return Err(SandboxStoreError::Corrupt("invalid Agent home slot".into()));
    }
    let mut paths = vec![IncarnationPath {
        incarnation_id: slot.into(),
        path: format!("/home/cma/.cma/agents/{slot}"),
    }];
    if snapshot.worktree.status == WorktreeStatus::Removed {
        // A previous checkout removal still needs its original identity, but
        // only the surviving Agent slot requires another cleanup obligation.
        qualify_removed_checkout(snapshot, worktree_key).ok_or(SandboxStoreError::Conflict)?;
        return Ok(paths);
    }
    if let Some(key) = worktree_key {
        if key.len() != 64
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || snapshot.worktree.path
                != format!(
                    "{}/.worktrees/{}",
                    snapshot.workspace.path, snapshot.worktree.name
                )
        {
            return Err(SandboxStoreError::Corrupt(
                "invalid retained Worktree identity".into(),
            ));
        }
        paths.push(IncarnationPath {
            incarnation_id: key.into(),
            path: snapshot.worktree.path.clone(),
        });
    } else if snapshot.worktree.status == WorktreeStatus::Ready {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(paths)
}

fn qualify_removed_checkout(snapshot: &ControlSnapshot, key: Option<&str>) -> Option<()> {
    let tree = &snapshot.worktree;
    let workspace = &snapshot.workspace;
    let original_branch = format!("cma/{}", tree.name);
    if tree
        .name
        .strip_prefix("wt-")
        .and_then(|number| number.parse::<u64>().ok())
        .is_none_or(|number| number == 0)
        || tree.path != format!("{}/.worktrees/{}", workspace.path, tree.name)
    {
        return None;
    }
    let Some(key) = key else {
        return (tree.branch == original_branch
            && !snapshot.row.contains_key("runtime_attachment")
            && super::super::undispatched::no_open_record(&snapshot.row, &snapshot.agent))
        .then_some(());
    };
    if key.len() != 64
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || tree.base_commit.is_empty()
        || workspace.resolved_commit.as_ref() != Some(&tree.base_commit)
    {
        return None;
    }
    let materialized_branch = format!("{original_branch}-{key}");
    // Startup admission creates the first numbered operation. Later claims
    // and control preemption preserve its deterministic effect identity.
    let startup_operation = crate::store::agents::startup_operation_id(
        &snapshot.agent.origin,
        &snapshot.agent.owner,
        &snapshot.agent.creation_key,
    );
    let startup_key =
        layer2_core::DeterministicKeyTree::new(snapshot.agent.id.as_str(), &startup_operation, 1)
            .supervisor_operation_key("open_agent_complete");
    if startup_operation.is_empty() || startup_key.as_str() != key {
        return None;
    }
    let provenance: MutationProvenance = if snapshot.row.contains_key("startup_ready_receipt") {
        let witness = snapshot.row.get_document("startup_ready_receipt").ok()?;
        let proof: AgentStartupReady =
            mongodb::bson::deserialize_from_document(witness.get_document("proof").ok()?.clone())
                .ok()?;
        let source: Worktree = mongodb::bson::deserialize_from_document(
            witness.get_document("worktree_source").ok()?.clone(),
        )
        .ok()?;
        let ready: Worktree = mongodb::bson::deserialize_from_document(
            witness.get_document("worktree").ok()?.clone(),
        )
        .ok()?;
        let provenance: MutationProvenance = mongodb::bson::deserialize_from_document(
            witness.get_document("open_provenance").ok()?.clone(),
        )
        .ok()?;
        let operation = witness.get_str("operation_id").ok()?;
        let opened: AgentLogEntry =
            mongodb::bson::deserialize_from_bson(witness.get_array("logs").ok()?.first()?.clone())
                .ok()?;
        let receipt = OriginalOpenReceipt::from_startup(
            startup_operation.clone(),
            provenance.originating_fence,
            &proof,
            opened.appended_at.clone(),
        )?;
        if operation != startup_operation
            || witness
                .get_i64("originating_fence")
                .ok()
                .and_then(|fence| u64::try_from(fence).ok())
                != Some(provenance.originating_fence)
            || witness.get_str("agent_created_at").ok() != Some(snapshot.agent.created_at.as_str())
            || witness.get_str("open_request_sha256").ok()
                != Some(proof.open_request_sha256.as_str())
            || proof.agent_id != snapshot.agent.id
            || proof.effect_key != key
            || proof.worktree_path != tree.path
            || proof.worktree_branch != tree.branch
            || proof.worktree_base_commit != tree.base_commit
            || opened.agent_id != snapshot.agent.id
            || !matches!(&opened.kind, AgentLogKind::ConversationOpened {
                conversation_id, runtime_generation,
            } if *conversation_id == proof.conversation_id && *runtime_generation == proof.runtime_generation)
            || tree.branch != materialized_branch
            || source.status != WorktreeStatus::Creating
            || source.branch != original_branch
            || (!source.base_commit.is_empty() && source.base_commit != tree.base_commit)
            || ready.status != WorktreeStatus::Ready
            || ready.branch != tree.branch
            || ready.base_commit != tree.base_commit
            || !same_checkout(&source, tree)
            || !same_checkout(&ready, tree)
            || snapshot
                .agent
                .work
                .original_open
                .as_ref()
                .is_some_and(|stored| *stored != receipt)
        {
            return None;
        }
        provenance
    } else {
        let payload: OpenAgentCompletePayload = mongodb::bson::deserialize_from_document(
            snapshot
                .row
                .get_document("startup_open_payload")
                .ok()?
                .clone(),
        )
        .ok()?;
        if payload.rt_op_id != key
            || payload.resources.agent_id.as_str() != snapshot.agent.id.as_str()
            || payload.resources.worktree.workspace != workspace.name
            || payload.resources.worktree.name != tree.name
            || payload.resources.base != tree.base_commit
            || (tree.branch != materialized_branch && tree.branch != original_branch)
            || snapshot
                .agent
                .work
                .original_open
                .as_ref()
                .is_some_and(|receipt| {
                    receipt.operation_id != key
                        || !layer2_core::profiles::content_digest(&payload)
                            .is_ok_and(|digest| digest == receipt.request_sha256)
                })
        {
            return None;
        }
        mongodb::bson::deserialize_from_document(
            snapshot
                .row
                .get_document("startup_open_provenance")
                .ok()?
                .clone(),
        )
        .ok()?
    };
    let home_identity = snapshot
        .sandbox
        .lifecycle
        .home
        .as_ref()?
        .attachment()?
        .identity()
        .ok()?;
    (provenance.originating_fence == 1
        && provenance.runtime.sandbox_id == snapshot.sandbox.id.as_str()
        && provenance.runtime.generation > 0
        && !provenance.runtime.boot_id.is_empty()
        && provenance.runtime.home_identity == home_identity
        && provenance.workspace_id.as_deref() == Some(workspace.id.as_str()))
    .then_some(())
}

fn same_checkout(saved: &Worktree, current: &Worktree) -> bool {
    saved.id == current.id
        && saved.workspace_id == current.workspace_id
        && saved.sandbox_id == current.sandbox_id
        && saved.owner == current.owner
        && saved.name == current.name
        && saved.path == current.path
        && saved.agent_id == current.agent_id
}

pub(in crate::store) async fn settle_delete_companions(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    snapshot: &ControlSnapshot,
    lease: &ActiveOpLease,
    tombstones: Option<(u64, Vec<IncarnationPath>)>,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let current = &snapshot.agent;
    fence_control_lineage(store, snapshot, &lease.op_id, tx)
        .await
        .map_err(lineage_error)?;
    if let Some((sandbox_fence, paths)) = tombstones {
        store
            .append_dir_tombstones(
                tx,
                &TombstoneParent {
                    sandbox: &snapshot.sandbox,
                    op_fence: sandbox_fence,
                },
                &paths,
            )
            .await
            .map_err(|error| match error {
                crate::store::workspace_admission::ApplyError::Domain(error) => error,
                crate::store::workspace_admission::ApplyError::Retry(error)
                | crate::store::workspace_admission::ApplyError::Driver(error) => {
                    unavailable_store(error)
                }
            })?;
    }
    settle_removed_worktree(store, tx, snapshot, lease).await?;
    for event in [
        (snapshot.worktree.status != WorktreeStatus::Removed).then(|| {
            SandboxEventKind::WorktreeRemoved {
                workspace_id: current.workspace_id.clone(),
                worktree_id: current.worktree_id.clone(),
            }
        }),
        Some(SandboxEventKind::AgentDeleted {
            agent_id: current.id.clone(),
        }),
    ]
    .into_iter()
    .flatten()
    {
        crate::store::sandbox_events::append_in_transaction(
            store,
            tx,
            &current.sandbox_id,
            at.into(),
            event,
        )
        .await
        .map_err(|error| match error {
            crate::store::sandbox_events::TransactionEventError::Domain(error) => error,
            crate::store::sandbox_events::TransactionEventError::Driver(error) => {
                unavailable_store(error)
            }
        })?;
    }
    Ok(())
}

async fn settle_removed_worktree(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    snapshot: &ControlSnapshot,
    lease: &ActiveOpLease,
) -> Result<(), SandboxStoreError> {
    let mut removed = snapshot.worktree.clone();
    if removed.status == WorktreeStatus::Removed {
        return Ok(());
    }
    removed.status = WorktreeStatus::Removed;
    removed.revision = removed
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    let lease = mongodb::bson::serialize_to_document(lease).map_err(unavailable_store)?;
    match preempt_with_fence(
        &store.worktrees,
        tx,
        removed.id.as_str(),
        lease,
        doc! {"$set": worktree_replacement_fields(&removed)?},
    )
    .await
    .map_err(guard_error)?
    {
        PreemptionOutcome::Applied { .. } => Ok(()),
        _ => Err(SandboxStoreError::Conflict),
    }
}
