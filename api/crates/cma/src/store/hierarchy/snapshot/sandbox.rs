//! Configure the existing application read concerns and forward the caller session.
use super::{agent_projection::AgentReader, *};
use crate::store::agent_access_requests::Error as ApprovalError;
use crate::store::work_schema::credential_maintenance::read_renewal_notice;
use cma_core_store::snapshot_sandbox_read::{self, SnapshotCollections};
use layer2_core::sandbox::Sandbox;

pub(super) async fn read<R: AgentReader>(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
) -> Result<Option<SandboxHierarchyRecord<R::Record>>, Error> {
    let snapshot = store.sandbox_snapshot_reads;
    snapshot_sandbox_read::read::<R, _, Error>(
        SnapshotCollections {
            sandboxes: &collection(&store.sandboxes, snapshot),
            workspaces: &collection(&store.workspaces, snapshot),
            worktrees: &collection(&store.worktrees, snapshot),
            agents: &collection(&store.agents, snapshot),
            snapshot,
            batched: store.sandbox_batched_reads,
        },
        id,
        session,
        read_sandbox,
        read_workspace,
        (store, read_notice),
    )
    .await
}

/// Read the renewal notice of this row, and only for a visible notice the Agent that asks for it.
fn read_notice<'a>(
    store: &'a MongoSandboxStore,
    document: &'a Document,
    sandbox: &'a Sandbox,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(bool, Option<AgentId>), Error>> {
    Box::pin(async move {
        if !read_renewal_notice(document, sandbox)? {
            return Ok((false, None));
        }
        let agent = store
            .renewal_approval_agent(sandbox, session)
            .await
            .map_err(|error| match error {
                ApprovalError::Driver(error) => Error::Driver(error),
                _ => Error::Domain(SandboxStoreError::Corrupt(
                    "invalid service approval".into(),
                )),
            })?;
        Ok((true, agent))
    })
}
