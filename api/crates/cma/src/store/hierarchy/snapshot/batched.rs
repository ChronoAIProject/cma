//! Supply the application snapshot collection and decoders to the child reader.
use super::{agent_projection::AgentReader, *};
use cma_core_store::snapshot_batched_children::{self, Children};

pub(super) async fn read<R: AgentReader>(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
) -> Result<Option<Children<R::Record>>, Error> {
    snapshot_batched_children::read::<R, Error>(
        &collection(&store.workspaces, true),
        store.worktrees.name(),
        store.agents.name(),
        id,
        session,
        read_workspace,
    )
    .await
}
