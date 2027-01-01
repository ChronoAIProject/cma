verus! {
    pub open spec fn initial_worktree_agent_rule(
        worktree: &InitialWorktree<'_>,
        agent: &InitialAgent<'_>,
        accepted: bool,
    ) -> bool {
        let parents = (agent.worktree@, agent.workspace@, agent.sandbox@, agent.owner@);
        let aggregate = (worktree.id@, worktree.workspace@, worktree.sandbox@, worktree.owner@);
        accepted == (
            (worktree.revision, agent.revision, agent.last_seq) == (1u64, 1u64, 0u64)
                && parents == aggregate
                && (worktree.attached_agent matches Some(attached) && attached@ == agent.id@)
        )
    }

    pub open spec fn workspace_event_rule(
        workspace: &WorkspaceFields<'_>,
        event: &WorkspaceEvent<'_>,
        accepted: bool,
    ) -> bool {
        accepted == match event {
            WorkspaceEvent::Ready { id, commit } => {
                (workspace.status@, workspace.id@) == ("ready"@, id@)
                    && (workspace.commit matches Some(stored) && stored@ == commit@)
            }
            WorkspaceEvent::Failed { id, failure } => {
                (workspace.status@, workspace.id@) == ("failed"@, id@)
                    && (workspace.failure matches Some(stored)
                        && (stored.class@, stored.detail@) == (failure.class@, failure.detail@))
            }
            WorkspaceEvent::Removed { id } => {
                (workspace.status@, workspace.id@) == ("removed"@, id@)
            }
            WorkspaceEvent::Other => false,
        }
    }

    pub open spec fn workspace_ready_transition_rule(
        current: &ReadyWorkspace<'_>, requested: &ReadyWorkspace<'_>, next: ReadyWrite<'_>,
    ) -> bool {
        let ready = requested.status is Ready;
        let lineage = current.status is Preparing && current.owner@ == requested.owner@
            && current.sandbox_id@ == requested.sandbox_id@;
        &&& (next is Skip) <==> !ready
        &&& (next is Refuse) <==> ready && !lineage
        &&& (match next {
            ReadyWrite::ReadParent { sandbox_id } => ready && lineage && sandbox_id@ == current.sandbox_id@,
            _ => true,
        })
    }

    pub open spec fn workspace_ready_parent_rule(
        owner: &str, parent_owner: &str, status: SandboxStatus, next: ReadyParent,
    ) -> bool {
        &&& (next is Refuse) <==> owner@ != parent_owner@
        &&& (next is Active) <==> owner@ == parent_owner@ && status is Active
        &&& (next is CheckBootstrap) <==> owner@ == parent_owner@ && !(status is Active)
    }
}
