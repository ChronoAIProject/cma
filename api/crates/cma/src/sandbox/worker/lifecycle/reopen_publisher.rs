use std::collections::BTreeMap;

use layer2_core::sandbox::store::{SandboxStoreError, WorktreeStore};
use layer2_core::sandbox::{Agent, Worktree, WorktreeStatus};

use super::SandboxWorker;

impl SandboxWorker {
    pub(super) async fn lifecycle_worktrees(
        &self,
        agents: &[&Agent],
    ) -> Result<BTreeMap<layer2_core::AgentId, Worktree>, SandboxStoreError> {
        let mut worktrees = BTreeMap::new();
        for agent in agents {
            let worktree =
                WorktreeStore::get_worktree(self.dependencies.store.as_ref(), &agent.worktree_id)
                    .await?
                    .ok_or(SandboxStoreError::NotFound)?;
            if worktree.status != WorktreeStatus::Ready
                || agent.validate_prerequisites(&worktree).is_err()
            {
                return Err(SandboxStoreError::Corrupt(
                    "restored agent worktree lineage is invalid".into(),
                ));
            }
            worktrees.insert(agent.id.clone(), worktree);
        }
        Ok(worktrees)
    }
}
