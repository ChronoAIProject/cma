//! Lend the removal writes to Core Store and settle what a Paused Sandbox leaves open.

use super::*;
use crate::store::agent_log_segments::transaction_scope::{StoreScope, TransactionScope};
use crate::store::workspace_admission::commit::{
    read_claimed_removal_children, read_removal_children, settle_paused_workspace_removal,
    settle_workspace_removal, stage_workspace_removal,
};
use crate::store::workspace_worker_store::child_controls;
use cma_core_store::workspace_removal_cascade::stage_child_controls;
pub(in crate::store) use cma_core_store::workspace_removal_preparation::PreparedWorkspaceRemoval;
use cma_core_store::workspace_removal_preparation::{
    self, rules::use_claimed_removal_reader, RemovalPort,
};
use futures_util::future::BoxFuture;
use layer2_core::ids::{SubjectId, WorkspaceId};
use layer2_core::sandbox::lifecycle::ActiveOpLease;

impl RemovalPort for MongoSandboxStore {
    const RETIREMENT_ACTION: &'static str = crate::store::native_retirement_action::FIELD;

    // formal: no decision — Bind the current claimed removal reader to its session.
    fn claimed_children<'a>(
        &'a self,
        workspace: &'a Workspace,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<RemovalChildren, ApplyError>> {
        Box::pin(read_claimed_removal_children(self, workspace, session))
    }

    fn stage_removal<'a>(
        &'a self,
        session: &'a mut ClientSession,
        workspace: &'a mut Workspace,
        predecessor: &'a Document,
        previous: Option<&'a ActiveOpLease>,
        children: &'a RemovalChildren,
        now: &'a str,
    ) -> BoxFuture<'a, Result<ActiveOpLease, ApplyError>> {
        Box::pin(stage_workspace_removal(
            self,
            session,
            workspace,
            predecessor,
            previous,
            children,
            now,
        ))
    }

    fn settle_removal<'a>(
        &'a self,
        session: &'a mut ClientSession,
        workspace: Workspace,
        lease: &'a ActiveOpLease,
        now: &'a str,
    ) -> BoxFuture<'a, Result<Workspace, ApplyError>> {
        Box::pin(settle_workspace_removal(
            session, self, workspace, lease, now,
        ))
    }
}

pub(in crate::store) async fn prepare_removal(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
    owner: &SubjectId,
    now: &str,
    claimed: Option<&Workspace>,
    session: &mut ClientSession,
) -> Result<PreparedWorkspaceRemoval, ApplyError> {
    workspace_removal_preparation::prepare_removal(
        store.core(),
        session,
        store,
        id,
        owner,
        now,
        claimed,
    )
    .await
}

// formal: blocked — Run the Paused child controls and same-session reread selected by the Core Store rules before terminal settlement. | MongoDB session and Layer 2 child controls | Apply the selected reuse or reread decision before settling the Workspace. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::paused_removal_tests::admission_replay::claimed_paused_workspace_removal_rereads_the_settled_agent
pub(in crate::store) async fn apply_removal(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
    owner: &SubjectId,
    at: &str,
    claimed: Option<&Workspace>,
    mut scope: TransactionScope<'_>,
) -> Result<Workspace, ApplyError> {
    let PreparedWorkspaceRemoval { workspace, paused } = scope
        .prepare_workspace_removal(store, id, owner, at, claimed)
        .await?;
    let Some(prepared) = paused else {
        return Ok(workspace);
    };

    let claimed_read = use_claimed_removal_reader(&claimed);
    let reuse = if claimed_read {
        prepared.children.paused_can_reuse_victims()
    } else {
        prepared.children.agents.is_empty() && prepared.children.is_terminal()
    };
    let (session, children) = if reuse {
        (scope.release(), prepared.children)
    } else {
        Box::pin(stage_child_controls(
            &child_controls(store),
            &mut scope,
            &prepared.lease,
            prepared.parent.status,
            &prepared.children.agents,
            at,
        ))
        .await?;
        let session = scope.release();
        let children = if claimed_read {
            read_claimed_removal_children(store, &workspace, session).await?
        } else {
            read_removal_children(store, &workspace, session).await?
        };
        let ready = if claimed_read {
            children.paused_can_settle_reread(&prepared.children)
        } else {
            children.matches_children(&prepared.children) && children.is_terminal()
        };
        if !ready {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        (session, children)
    };
    settle_paused_workspace_removal(
        session,
        store,
        workspace,
        &prepared.lease,
        &TombstoneParent {
            sandbox: &prepared.parent,
            op_fence: prepared.parent_fence,
        },
        &children,
        at,
    )
    .await
}
