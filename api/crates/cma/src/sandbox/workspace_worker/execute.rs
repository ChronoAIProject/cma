use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use layer2_core::agent_ownership::ScopedCandidate;

impl WorkspaceWorker {
    pub(crate) async fn run_due_in(
        &self,
        now: SystemTime,
        routing: &DispatchRouting,
    ) -> Result<usize, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let Some(view) = routing.snapshot(started) else {
            return Ok(0);
        };
        let Some(scope) = view.work_scope() else {
            return Ok(0);
        };
        let page = self
            .dependencies
            .store
            .due_workspace_work_in(&scope, &rfc3339_at(now), None, WORK_BATCH_SIZE)
            .await?;
        let mut completed = 0;
        let mut first_error = None;
        for candidate in page.candidates {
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
        if workspace.id != candidate.id.id
            || workspace.sandbox_id != candidate.sandbox_id
            || !workspace
                .work
                .lease
                .as_ref()
                .is_some_and(|lease| lease.holder == scope.member_instance_id)
        {
            return Err(SandboxStoreError::Corrupt(
                "Workspace claim changed identity or holder".into(),
            ));
        }
        let may_dispatch = || {
            routing
                .snapshot(tokio::time::Instant::now())
                .is_some_and(|view| {
                    view.work_scope().is_some_and(|current| {
                        current.member_instance_id == scope.member_instance_id
                            && current.accepts(candidate)
                    })
                })
        };
        if !may_dispatch() {
            return Ok(false);
        }
        if self.config.renewable_work || workspace.work.authority_protocol.is_some() {
            return self
                .run_renewable(workspace, now, claiming, &may_dispatch)
                .await;
        }
        self.execute(workspace, now).await?;
        Ok(true)
    }

    pub(super) async fn execute(
        &self,
        workspace: Workspace,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        if workspace.work.step == WorkspaceWorkStep::Remove {
            let parent = self
                .dependencies
                .store
                .get_sandbox(&workspace.sandbox_id)
                .await?
                .ok_or(SandboxStoreError::NotFound)?;
            if parent.retirement_archive_pending() {
                return Err(SandboxStoreError::Conflict);
            }
            if self.settle_paused_removal(&parent, &workspace, now).await? {
                return Ok(());
            }
        }
        match workspace.work.step {
            WorkspaceWorkStep::Prepare => self.prepare(workspace, now).await,
            WorkspaceWorkStep::RecoverPrepare => self.recover_prepare(workspace, now).await,
            WorkspaceWorkStep::Setup => self.setup(workspace, now).await,
            WorkspaceWorkStep::Remove => self.remove(workspace, now).await,
            WorkspaceWorkStep::None => Err(SandboxStoreError::Conflict),
        }
    }
}
