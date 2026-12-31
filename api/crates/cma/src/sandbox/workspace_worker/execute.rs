use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::lifecycle_diagnostics::Operation;
use cma_sandbox_ops::workspace_worker::execution_rules::{
    scoped_workspace_claim_matches, scoped_workspace_member_matches,
};
use layer2_core::agent_ownership::ScopedCandidate;

impl WorkspaceWorker {
    pub(crate) async fn run_due_in(
        &self,
        now: SystemTime,
        routing: &DispatchRouting,
    ) -> Result<usize, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let candidates = {
            let mut after = self.scoped_due_after.lock().await;
            let view = routing.snapshot(tokio::time::Instant::now());
            let Some(scope) = view.as_ref().and_then(|view| view.work_scope()) else {
                *after = None;
                return Ok(0);
            };
            let cursor = after.as_ref().filter(|cursor| scope.accepts_cursor(cursor));
            let page = self
                .dependencies
                .store
                .due_workspace_work_in(&scope, &rfc3339_at(now), cursor, WORK_BATCH_SIZE)
                .await?;
            *after = page.next;
            page.candidates
        };
        let mut completed = 0;
        let mut first_error = None;
        for candidate in candidates {
            match Box::pin(self.run_one_in(&candidate, now + started.elapsed(), routing)).await {
                Ok(true) => completed += 1,
                Ok(false) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(completed), Err)
    }

    async fn run_one_in(
        &self,
        candidate: &ScopedCandidate<Workspace>,
        now: SystemTime,
        routing: &DispatchRouting,
    ) -> Result<bool, SandboxStoreError> {
        let claiming = tokio::time::Instant::now();
        let Some(view) = routing.snapshot(claiming) else {
            return Ok(false);
        };
        let Some(scope) = view.work_scope().filter(|scope| scope.accepts(candidate)) else {
            return Ok(false);
        };
        let claim = self.dependencies.store.claim_workspace_work_in(
            &scope,
            candidate,
            rfc3339_at(now),
            rfc3339_at(now + self.config.lease_duration),
        );
        let Some(workspace) = self.await_claim(claim).await? else {
            return Ok(false);
        };
        if !scoped_workspace_claim_matches(
            (candidate.id.id.as_str(), candidate.sandbox_id.as_str()),
            (workspace.id.as_str(), workspace.sandbox_id.as_str()),
            workspace
                .work
                .lease
                .as_ref()
                .map(|lease| lease.holder.as_str()),
            scope.member_instance_id,
        ) {
            return Err(SandboxStoreError::Corrupt(
                "Workspace claim changed identity or holder".into(),
            ));
        }
        if let Some(diagnostics) = Operation::workspace(&workspace) {
            diagnostics.claimed();
        }
        let may_dispatch = || {
            routing
                .snapshot(tokio::time::Instant::now())
                .is_some_and(|view| {
                    view.work_scope().is_some_and(|current| {
                        scoped_workspace_member_matches(
                            scope.member_instance_id,
                            current.member_instance_id,
                        ) && current.accepts(candidate)
                    })
                })
        };
        if !may_dispatch() {
            return Ok(false);
        }
        self.run_renewable(workspace, now, claiming, &may_dispatch)
            .await
    }

    pub(super) async fn execute(
        &self,
        workspace: Workspace,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        match workspace.status {
            WorkspaceStatus::Preparing => self.initialize(workspace, now).await,
            WorkspaceStatus::Removing => self.remove(workspace, now).await,
            _ => Err(SandboxStoreError::Conflict),
        }
    }
}
