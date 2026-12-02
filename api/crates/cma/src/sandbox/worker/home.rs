//! Run cold Create allocation and Home progress under the admitted operation fence.

use std::time::SystemTime;

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxStoreError};
use layer3_adapter::HomeVolumeRequest;

use super::fenced_timeout::{OperationContext, PhaseBError};
use super::native_create::{provider_failure, retry};
use super::support::funding_failure;
use crate::store::MongoSandboxStore;

use super::SandboxWorker;

/// Guarded persistence for allocation steps shared with the numbered fixture.
#[async_trait::async_trait]
pub(super) trait ColdCreateProgress: Sync {
    fn now(&self) -> SystemTime;
    fn require_placement(&self, ctx: &OperationContext) -> Result<(), PhaseBError>;
    async fn record_dispatch(
        &self,
        ctx: &OperationContext,
        home: Option<&HomeVolumeRequest>,
    ) -> Result<TransitionOutcome, SandboxStoreError>;
    async fn save_progress(
        &self,
        ctx: &OperationContext,
        revision: u64,
        parent: &Sandbox,
    ) -> Result<TransitionOutcome, SandboxStoreError>;
}

#[async_trait::async_trait]
impl ColdCreateProgress for MongoSandboxStore {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn require_placement(&self, ctx: &OperationContext) -> Result<(), PhaseBError> {
        super::require_sandbox_provider_placement(ctx)
    }

    async fn record_dispatch(
        &self,
        ctx: &OperationContext,
        home: Option<&HomeVolumeRequest>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        match home {
            Some(home) => self.begin_cold_home_dispatch(ctx, home).await,
            None => self.begin_cold_create_allocation(ctx).await,
        }
    }

    async fn save_progress(
        &self,
        ctx: &OperationContext,
        revision: u64,
        parent: &Sandbox,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.save_cold_create_progress(ctx, revision, parent).await
    }
}

impl SandboxWorker {
    pub(super) async fn bind_cold_runtime(
        &self,
        store: &impl ColdCreateProgress,
        ctx: &OperationContext,
        mut parent: Sandbox,
    ) -> Result<(), PhaseBError> {
        if parent.runtime.is_some() {
            return Ok(());
        }
        confirmed_dispatch(ctx, store.record_dispatch(ctx, None).await)?;
        if parent.work.execution.is_none() {
            parent.work.execution = Some(self.config.execution);
            save_progress(store, ctx, &mut parent).await?;
        }
        let adapter = self.dependencies.adapter.as_ref();
        if parent.lifecycle.home.is_none() {
            let policy = self.config.home_policy.clone().ok_or(PhaseBError::Fatal)?;
            let key = ctx.keys().supervisor_operation_key("home-allocation");
            let home = layer2_core::sandbox::SandboxHome {
                request: layer3_adapter::HomeVolumeRequest {
                    volume_id: format!("home_{key}"),
                    sandbox_id: parent.id.to_string(),
                    policy,
                    scope: None,
                },
                receipt: None,
                released: false,
                native_pool: None,
            };
            home.validate(&parent.id).map_err(|_| PhaseBError::Fatal)?;
            let mut request = self.cold_provision_request(ctx, &parent).await?;
            request.native_canary_image = self
                .dependencies
                .store
                .canary_runtime_image(&parent)
                .await
                .map_err(|_| retry(ctx))?;
            store.require_placement(ctx)?;
            let home = crate::sandbox::home_native::reserve(adapter, &request, home)
                .await
                .map_err(|error| provider_failure(ctx, error))?;
            parent.lifecycle.home = Some(Box::new(home));
            save_progress(store, ctx, &mut parent).await?;
        }
        loop {
            if let Some(home) = parent.lifecycle.home.as_deref().filter(|home| {
                home.native_pool.is_none() && home.receipt.is_none() && !home.released
            }) {
                // Rollback must be able to find the exact allocation even if prepare's
                // reply never reaches a worker. Recheck the persisted route on takeover.
                let scope = home.request.scope.as_ref().ok_or(PhaseBError::Fatal)?;
                if !adapter
                    .home_volumes()
                    .is_some_and(|storage| storage.accepts_scope(scope))
                {
                    return Err(PhaseBError::Fatal);
                }
                confirmed_dispatch(ctx, store.record_dispatch(ctx, Some(&home.request)).await)?;
            }
            store.require_placement(ctx)?;
            let Some(next) = crate::sandbox::home::next_home(
                adapter,
                &parent.id,
                parent.lifecycle.home.as_deref(),
                None,
            )
            .await
            .map_err(|error| provider_failure(ctx, error))?
            else {
                break;
            };
            parent.lifecycle.home = Some(Box::new(next));
            save_progress(store, ctx, &mut parent).await?;
        }
        let mut request = self.cold_provision_request(ctx, &parent).await?;
        let runtime_version = request
            .spec
            .runtime_image
            .clone()
            .ok_or(PhaseBError::Fatal)?;
        request.funded_until = self
            .funding
            .ensure_coverage(&parent, store.now())
            .await
            .map_err(|error| {
                if funding_failure(error).is_retryable() {
                    retry(ctx)
                } else {
                    PhaseBError::Fatal
                }
            })?;
        confirmed_dispatch(ctx, store.record_dispatch(ctx, None).await)?;
        store.require_placement(ctx)?;
        let handle = adapter
            .provision_runtime(&request)
            .await
            .map_err(|error| provider_failure(ctx, error))?;
        let status = crate::sandbox::runtime_attachment::provisioned_runtime_status(
            adapter,
            &request.spec,
            &handle,
            request.generation,
        )
        .await
        .map_err(|error| provider_failure(ctx, error))?
        .ok_or(PhaseBError::Fatal)?;
        parent.runtime = Some(RuntimeBinding {
            boot_id: Some(status.boot_id),
            runtime_id: handle.0,
            runtime_version,
            provision_generation: Some(ctx.runtime_generation),
            bound_at: rfc3339_at(store.now()),
        });
        parent.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
        save_progress(store, ctx, &mut parent).await
    }
}

fn confirmed_dispatch(
    ctx: &OperationContext,
    outcome: Result<TransitionOutcome, layer2_core::sandbox::SandboxStoreError>,
) -> Result<(), PhaseBError> {
    match outcome.map_err(|_| retry(ctx))? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::StaleFence => Err(PhaseBError::CustodyLost),
        TransitionOutcome::Superseded => Err(retry(ctx)),
    }
}

async fn save_progress(
    store: &impl ColdCreateProgress,
    ctx: &OperationContext,
    parent: &mut Sandbox,
) -> Result<(), PhaseBError> {
    let revision = parent.revision;
    parent.revision = revision.checked_add(1).ok_or(PhaseBError::Fatal)?;
    parent.updated_at = parent.updated_at.clone().max(rfc3339_at(store.now()));
    confirmed_dispatch(ctx, store.save_progress(ctx, revision, parent).await)
}
