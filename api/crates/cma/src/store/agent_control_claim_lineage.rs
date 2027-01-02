//! Parent fencing for writers holding a numbered Agent control claim.

use super::{
    active_parent_filter, without_ledger_maintenance, ControlSnapshot, LineageError,
    MongoSandboxStore, CONTROL_MARKER_FIELD, DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::store::AgentControlStoreError;
use mongodb::bson::doc;

pub(super) enum NumberedLineage {
    Claim,
    Claimed,
    RestartWithActiveParents,
}

pub(super) async fn fence_numbered_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
    mode: NumberedLineage,
) -> Result<(), LineageError> {
    use cma_core_store::operation_rules::control_lineage_rules::{
        control_lineage_step, ControlLineage, ControlLineageProgress, ControlLineageStep,
        LineageParent, LineageParentFilter,
    };

    let input = ControlLineage {
        operation: operation_id,
        incumbent: snapshot
            .agent
            .operation_lease()
            .map(|lease| (lease.op_kind, lease.op_id.as_str())),
        agent: snapshot.agent.id.as_str(),
        owner: snapshot.agent.owner.as_str(),
        agent_workspace: snapshot.agent.workspace_id.as_str(),
        agent_sandbox: snapshot.agent.sandbox_id.as_str(),
        worktree: LineageParent {
            id: snapshot.worktree.id.as_str(),
            revision: snapshot.worktree.revision,
        },
        workspace: LineageParent {
            id: snapshot.workspace.id.as_str(),
            revision: snapshot.workspace.revision,
        },
        sandbox: LineageParent {
            id: snapshot.sandbox.id.as_str(),
            revision: snapshot.sandbox.revision,
        },
        workspace_status: snapshot.workspace.status,
        local_claim: matches!(mode, NumberedLineage::Claim),
        excludes_parent_cleanup: matches!(mode, NumberedLineage::RestartWithActiveParents),
    };
    let mut observed = ControlLineageProgress::default();
    loop {
        match control_lineage_step(&input, &observed) {
            ControlLineageStep::CheckUndispatched => {
                observed.undispatched = Some(
                    crate::store::agent_control_transaction::undispatched::qualifies(snapshot),
                );
            }
            ControlLineageStep::Fenced => return Ok(()),
            ControlLineageStep::Conflict => {
                return Err(LineageError::Domain(AgentControlStoreError::Conflict));
            }
            ControlLineageStep::Mark {
                filter,
                owner,
                revision,
                operation,
                advance_sequence,
            } => {
                let (collection, query) = match filter {
                    LineageParentFilter::Worktree {
                        id,
                        workspace,
                        sandbox,
                        agent,
                    } => (
                        &store.worktrees,
                        doc! {
                            "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                            "revision": revision, "workspace_id": workspace, "sandbox_id": sandbox,
                            "owner": owner, "record.agent_id": agent,
                        },
                    ),
                    LineageParentFilter::Workspace {
                        id,
                        sandbox,
                        status,
                        exclude_cleanup,
                    } => {
                        let mut query = doc! {
                            "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                            "revision": revision, "sandbox_id": sandbox, "owner": owner,
                        };
                        if let Some(status) = status {
                            query.insert("status", status.as_str());
                        }
                        (
                            &store.workspaces,
                            active_parent_filter(query, exclude_cleanup),
                        )
                    }
                    LineageParentFilter::Sandbox {
                        id,
                        exclude_cleanup,
                    } => {
                        let mut query = active_parent_filter(
                            doc! {
                                "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                                "revision": revision, "owner": owner,
                            },
                            exclude_cleanup,
                        );
                        if exclude_cleanup {
                            query.insert(
                                crate::store::native_retirement_action::FIELD,
                                doc! {"$exists": false},
                            );
                        }
                        (&store.sandboxes, without_ledger_maintenance(query))
                    }
                };
                // Replaying the same marker still takes a write conflict with a transition
                // that changes the parent's revision or lineage.
                let mutation = doc! {
                    "$set": { CONTROL_MARKER_FIELD: operation },
                    "$inc": { "agent_control_write_sequence": advance_sequence },
                };
                let matched = collection
                    .update_one(query, mutation)
                    .session(&mut *session)
                    .await
                    .map_err(LineageError::Driver)?
                    .matched_count;
                match filter {
                    LineageParentFilter::Worktree { .. } => {
                        observed.worktree_matches = Some(matched)
                    }
                    LineageParentFilter::Workspace { .. } => {
                        observed.workspace_matches = Some(matched)
                    }
                    LineageParentFilter::Sandbox { .. } => observed.sandbox_matches = Some(matched),
                }
            }
        }
    }
}
