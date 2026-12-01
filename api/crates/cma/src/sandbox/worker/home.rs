use std::time::SystemTime;

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxStoreError};
use layer3_adapter::{HomeVolumeRequest, RuntimeProvisionRequest};

use super::fenced_timeout::{OperationContext, PhaseBError};
use super::native_create::{provider_failure, retry};
use super::support::funding_failure;
use crate::store::MongoSandboxStore;

use super::{
    support::{adapter_failure, WorkerFailure},
    SandboxWorker,
};

/// Guarded persistence for allocation steps shared with the numbered fixture.
#[async_trait::async_trait]
pub(super) trait ColdCreateProgress: Sync {
    fn now(&self) -> SystemTime;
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

    pub(super) async fn prepare_sandbox_home(
        &self,
        sandbox: &mut Sandbox,
        now: SystemTime,
        recovery_image: Option<&str>,
    ) -> Result<Option<WorkerFailure>, SandboxStoreError> {
        let canary_image = self
            .dependencies
            .store
            .canary_runtime_image(sandbox)
            .await?;
        let native_pool = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.native_pool.as_ref());
        if canary_image.is_none()
            && native_pool.is_some_and(|pool| pool.request.pool.spec.cold_canary)
        {
            return Err(SandboxStoreError::Corrupt(
                "canary Sandbox is missing its runtime authority".into(),
            ));
        }
        if let Some(image) = &canary_image {
            let matches_home = match sandbox.lifecycle.home.as_ref() {
                Some(home) => native_pool.is_some_and(|pool| {
                    pool.request.pool.spec.cold_canary
                        && &pool.request.pool.spec.image == image
                        && home.request.policy.is_native_vct()
                        && home.request.policy.mounts_full_home()
                }),
                None => {
                    sandbox.runtime.is_none()
                        && self.config.home_policy.as_ref().is_some_and(|policy| {
                            policy.is_native_vct() && policy.mounts_full_home()
                        })
                }
            };
            if !matches_home {
                return Err(SandboxStoreError::Corrupt(
                    "canary Sandbox requires its exact native full-home allocation".into(),
                ));
            }
        }
        // A Ready warm reservation already verified this exact native home.
        // Keep the owner-side runtime inspection below as the live fence, but
        // avoid repeating the storage read before it. If the runtime vanished,
        // retain the marker so replacement provisioning re-enters this path.
        if sandbox.runtime.is_some()
            && sandbox
                .lifecycle
                .home
                .as_ref()
                .is_some_and(|home| home.native_pool.is_some() && home.attachment().is_some())
            && sandbox.work.prepared_installation_digest.is_some()
        {
            return Ok(None);
        }
        // Existing ephemeral bindings retain their exact request identity. A
        // later revival can allocate a home before restoring their checkpoint.
        if sandbox.runtime.is_some() && sandbox.lifecycle.home.is_none() {
            return Ok(None);
        }
        let mut release_retries = 0;
        loop {
            let mut timing = super::provision_timing::ProvisionTiming::new();
            let phase = home_phase(sandbox.lifecycle.home.as_deref());
            let mut release_fence = None;
            let deadline = self.initial_home_recheck_deadline(sandbox)?;
            let home = crate::sandbox::home::next_home(
                self.dependencies.adapter.as_ref(),
                &sandbox.id,
                sandbox.lifecycle.home.as_deref(),
                self.config.home_policy.as_ref(),
            );
            let next = match deadline {
                Some(deadline) => {
                    layer3_adapter::agent_sandbox::with_initial_native_home_readiness_recheck(
                        Some(deadline),
                        Box::pin(home),
                    )
                    .await
                }
                None => home.await,
            };
            let next = match next {
                Ok(Some(home)) if sandbox.lifecycle.home.is_none() => {
                    // A canary's pin comes from its verified receipt. An
                    // ordinary lifecycle may already own a released image.
                    let (admitted, released) = if canary_image.is_some() || recovery_image.is_some()
                    {
                        (None, None)
                    } else if let Some(admitted) =
                        super::initial_runtime::managed_desktop_creation_release(sandbox)
                    {
                        (Some(admitted), None)
                    } else {
                        let admitted = self
                            .dependencies
                            .store
                            .admitted_runtime_release(sandbox)
                            .await?;
                        let released = if admitted.is_none() {
                            self.config.release()
                        } else {
                            None
                        };
                        (admitted, released)
                    };
                    let mut request = RuntimeProvisionRequest::new(
                        sandbox.lifecycle.runtime_generation_high_water.max(1),
                        crate::sandbox::runtime_mapping::sandbox_spec(
                            sandbox,
                            &self.config.deployment_id,
                        )
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
                    );
                    if let Some(image) = recovery_image {
                        request.spec.runtime_image = Some(image.to_owned());
                    }
                    request.native_canary_image = canary_image.clone();
                    request.released = admitted.or_else(|| released.clone());
                    let reserved = crate::sandbox::home_native::reserve(
                        self.dependencies.adapter.as_ref(),
                        &request,
                        home,
                    )
                    .await
                    .and_then(|home| {
                        match (&self.config.released, &released) {
                            (Some(source), Some(released)) => source
                                .require_current(released)
                                .map(|()| home)
                                .map_err(|stale| {
                                    tracing::info!(
                                        sandbox_id = %sandbox.id,
                                        revision = released.revision,
                                        "home reservation retried after the released runtime changed"
                                    );
                                    layer3_adapter::AdapterError::Unavailable(stale.to_string())
                                }),
                            _ => Ok(home),
                        }
                    });
                    match reserved {
                        Ok(home) => {
                            if request.spec.runtime_image.is_none() {
                                release_fence = released;
                            }
                            home
                        }
                        Err(error) => return Ok(Some(adapter_failure(error))),
                    }
                }
                Ok(Some(home)) => home,
                Ok(None) => {
                    timing.completed(phase);
                    return Ok(None);
                }
                Err(error) => return Ok(Some(adapter_failure(error))),
            };
            timing.completed(phase);
            if !self
                .save_home(sandbox, next, now, release_fence.as_ref())
                .await?
            {
                release_retries += 1;
                if release_retries == 4 {
                    return Ok(Some(adapter_failure(
                        layer3_adapter::AdapterError::Unavailable(
                            layer3_adapter::StaleReleasedRuntime.to_string(),
                        ),
                    )));
                }
                continue;
            }
            timing.completed("home_persist");
        }
    }

    async fn save_home(
        &self,
        sandbox: &mut Sandbox,
        home: layer2_core::sandbox::SandboxHome,
        now: SystemTime,
        release: Option<&layer3_adapter::ReleasedRuntime>,
    ) -> Result<bool, SandboxStoreError> {
        for _ in 0..4 {
            let expected = sandbox.revision;
            let mut updated = sandbox.clone();
            updated.lifecycle.home = Some(Box::new(home.clone()));
            updated.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
            updated.updated_at = updated.updated_at.max(rfc3339_at(now));
            let saved = match release {
                Some(release) => {
                    self.dependencies
                        .store
                        .save_sandbox_against_release(
                            expected,
                            updated.clone(),
                            release,
                            layer2_core::released_runtime::ReleasedLane::Agent,
                        )
                        .await
                }
                None => {
                    self.dependencies
                        .store
                        .save_sandbox(expected, updated.clone())
                        .await
                }
            };
            match saved {
                Ok(()) => {
                    *sandbox = updated;
                    return Ok(true);
                }
                Err(SandboxStoreError::Conflict) => {
                    let current = self
                        .dependencies
                        .store
                        .get_sandbox(&sandbox.id)
                        .await?
                        .ok_or(SandboxStoreError::Conflict)?;
                    // Early Agent admission touches parent activity while this
                    // exact worker is creating its durable native Claim. Keep
                    // that metadata, but never rebase over a different lease,
                    // home, runtime, credential, phase, or deletion intent.
                    let mut previous = current.clone();
                    previous.revision = sandbox.revision;
                    previous.updated_at = sandbox.updated_at.clone();
                    previous.last_activity_at = sandbox.last_activity_at.clone();
                    if !layer2_core::sandbox::store::sandbox_content_matches(
                        Some(&previous),
                        sandbox,
                    ) {
                        return Err(SandboxStoreError::Conflict);
                    }
                    *sandbox = current;
                    if let (Some(source), Some(release)) = (&self.config.released, release) {
                        // The transaction can see a promotion before this replica's
                        // cache. Replan the uncommitted home before creating a Claim.
                        source.refresh_after_stale().await;
                        let refreshed = source.snapshot();
                        if refreshed.agent != release.agent
                            || refreshed.lane_revisions.map(|value| value.agent)
                                != release.lane_revisions.map(|value| value.agent)
                        {
                            tracing::info!(
                                sandbox_id = %sandbox.id,
                                captured_revision = release.revision,
                                current_revision = refreshed.revision,
                                "retrying home reservation after durable release changed"
                            );
                            return Ok(false);
                        }
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}

fn home_phase(home: Option<&layer2_core::sandbox::SandboxHome>) -> &'static str {
    let Some(home) = home else {
        return "home_reserve";
    };
    if home.receipt.is_some() {
        return "home_verify";
    }
    match home.native_pool.as_ref().map(|native| &native.claim) {
        Some(None) => "home_claim_create",
        Some(Some(claim)) if claim.sandbox_name.is_none() => "home_claim_assignment",
        Some(Some(_)) => "home_adoption",
        None => "home_legacy_prepare",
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
