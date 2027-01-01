//! Lend the removal writes to Core Store and settle what a Paused Sandbox leaves open.

use super::*;
use crate::store::agent_log_segments::transaction_scope::{StoreScope, TransactionScope};
use crate::store::workspace_admission::commit::{
    read_removal_children, settle_paused_workspace_removal, settle_workspace_removal,
    stage_workspace_removal,
};
use crate::store::workspace_worker_store::child_controls;
use cma_core_store::workspace_removal_cascade::stage_child_controls;
pub(in crate::store) use cma_core_store::workspace_removal_preparation::PreparedWorkspaceRemoval;
use cma_core_store::workspace_removal_preparation::{self, RemovalPort};
use futures_util::future::BoxFuture;
use layer2_core::ids::{SubjectId, WorkspaceId};
use layer2_core::sandbox::lifecycle::ActiveOpLease;

impl RemovalPort for MongoSandboxStore {
    const RETIREMENT_ACTION: &'static str = crate::store::native_retirement_action::FIELD;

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

    let (session, children) =
        if prepared.children.agents.is_empty() && prepared.children.is_terminal() {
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
            let children = read_removal_children(store, &workspace, session).await?;
            if !children.matches_children(&prepared.children) || !children.is_terminal() {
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
