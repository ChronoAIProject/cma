//! Configure the existing application read concerns and forward the caller session.
use super::{agent_projection::AgentReader, *};
use cma_core_store::snapshot_sandbox_read::{self, SnapshotCollections};

pub(super) async fn read<R: AgentReader>(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
) -> Result<Option<SandboxHierarchyRecord<R::Record>>, Error> {
    let snapshot = store.sandbox_snapshot_reads;
    snapshot_sandbox_read::read::<R, Error>(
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
    )
    .await
}
