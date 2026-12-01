use futures_util::{stream, StreamExt};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{
    PageRequest, SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxLifecycleStore,
    SandboxMutationGuard, SandboxReconciliationStore, SandboxStoreError,
};
use layer2_core::sandbox::{
    sandbox_checkpoint_due_with_interval, Agent, Sandbox, SandboxEventKind, SandboxPolicySource,
    SandboxWorkStep,
};

mod export;
mod lease;

use lease::CaptureClock;

const CLAIM_DURATION: Duration = Duration::from_secs(5 * 60);
const RETRY_DELAY: Duration = Duration::from_secs(30);
const PAGE_SIZE: u16 = 200;

pub(crate) trait OfflineSnapshotExportStore:
    SandboxLifecycleStore + SandboxReconciliationStore
{
}
impl<T> OfflineSnapshotExportStore for T where T: SandboxLifecycleStore + SandboxReconciliationStore {}

pub(crate) struct OfflineSnapshotExport {
    store: Arc<dyn OfflineSnapshotExportStore>,
    holder: String,
    policy: Arc<dyn SandboxPolicySource>,
    export: ExportDependencies,
}

#[derive(Clone)]
pub(crate) struct ExportDependencies {
    pub homes: Arc<dyn SnapshotExportStore>,
    pub objects: Arc<dyn SnapshotExportArchiveFactory>,
    pub image: String,
}

/// Bind object staging to the exact persisted snapshot attempt before any upload.
pub(crate) trait SnapshotExportArchiveFactory: Send + Sync {
    fn for_export(
        &self,
        sandbox_id: &str,
        epoch: u64,
        claim_fence: u64,
    ) -> layer3_adapter::Result<Arc<dyn layer3_adapter::hosted::CheckpointArchiveStore>>;
}

impl SnapshotExportArchiveFactory for crate::store::MongoCheckpointObjectStore {
    fn for_export(
        &self,
        sandbox_id: &str,
        epoch: u64,
        claim_fence: u64,
    ) -> layer3_adapter::Result<Arc<dyn layer3_adapter::hosted::CheckpointArchiveStore>> {
        self.for_snapshot_export(sandbox_id, epoch, claim_fence)
    }
}

pub(crate) trait SnapshotExportStore:
    layer3_adapter::HomeSnapshotStore
    + layer3_adapter::HomeSnapshotViewStore
    + layer3_adapter::HomeSnapshotExportJobStore
{
}
impl<T> SnapshotExportStore for T where
    T: layer3_adapter::HomeSnapshotStore
        + layer3_adapter::HomeSnapshotViewStore
        + layer3_adapter::HomeSnapshotExportJobStore
{
}

impl OfflineSnapshotExport {
    pub(crate) fn new(
        store: Arc<dyn OfflineSnapshotExportStore>,
        holder: String,
        policy: Arc<dyn SandboxPolicySource>,
        export: ExportDependencies,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            holder,
            policy,
            export,
        })
    }

    pub(crate) async fn run_once(&self, now: SystemTime) -> Result<usize, SandboxStoreError> {
        let clock = CaptureClock::new(now);
        let mut cursor = None;
        let mut progressed = 0;
        let mut first_error = None;
        loop {
            let page = self
                .store
                .sandbox_runtime_authority(
                    &PageRequest::new(PAGE_SIZE, cursor)
                        .map_err(|_| SandboxStoreError::InvalidPage)?,
                )
                .await?;
            let results = stream::iter(page.items)
                .map(|sandbox| {
                    layer2_core::agent_ownership::transport_observation_scope(
                        self.process(sandbox, &clock),
                    )
                })
                .buffer_unordered(4);
            tokio::pin!(results);
            while let Some(result) = results.next().await {
                match result {
                    Ok(changed) => progressed += usize::from(changed),
                    Err(SandboxStoreError::Conflict | SandboxStoreError::NotFound) => {}
                    Err(error) => {
                        tracing::warn!(%error, "offline snapshot export step failed");
                        first_error.get_or_insert(error);
                    }
                }
            }
            let Some(next) = page.next else { break };
            cursor = Some(next);
        }
        first_error.map_or(Ok(progressed), Err)
    }

    async fn process(
        &self,
        sandbox: Sandbox,
        clock: &CaptureClock,
    ) -> Result<bool, SandboxStoreError> {
        if sandbox.lifecycle.background_checkpoint.is_some() {
            return self.process_export(&sandbox, clock).await;
        }
        if sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .is_none()
        {
            return Ok(false);
        }
        let policy = self
            .policy
            .current_sandbox_policy()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        if !sandbox_checkpoint_due_with_interval(
            &sandbox,
            &rfc3339_at(clock.now()),
            policy.checkpoint_interval_seconds,
        ) {
            return Ok(false);
        }
        self.begin_export(&sandbox, clock).await?;
        Ok(true)
    }

    async fn commit(
        &self,
        current: &Sandbox,
        next: Sandbox,
        at: String,
    ) -> Result<(), SandboxStoreError> {
        let result = self
            .store
            .commit_sandbox_lifecycle(SandboxLifecycleMutation {
                guard: SandboxMutationGuard::capture(current),
                sandbox: next.clone(),
                agents: Vec::new(),
                agent_scope: SandboxLifecycleAgentScope::Touched,
                appended_at: at,
                events: vec![SandboxEventKind::WorkStepCompleted {
                    step: SandboxWorkStep::RunLifecycleOperation,
                }],
            })
            .await;
        if result.is_err() && self.store.get_sandbox(&current.id).await?.as_ref() == Some(&next) {
            return Ok(());
        }
        result
    }

    async fn agents(&self, sandbox: &Sandbox) -> Result<Vec<Agent>, SandboxStoreError> {
        let mut rows = Vec::new();
        let mut cursor = None;
        loop {
            let page = self
                .store
                .sandbox_agents(
                    &sandbox.id,
                    &PageRequest::new(PAGE_SIZE, cursor)
                        .map_err(|_| SandboxStoreError::InvalidPage)?,
                )
                .await?;
            rows.extend(page.items);
            if rows.len() > 256 {
                return Err(SandboxStoreError::Conflict);
            }
            let Some(next) = page.next else { break };
            cursor = Some(next);
        }
        Ok(rows)
    }
}

fn model_error(error: layer2_core::sandbox::SandboxModelError) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}
