//! Run cold Create allocation and Home progress under the admitted operation fence.

use cma_sandbox_ops::worker::home::{
    cold_home_entry, cold_home_execution, cold_home_guarded_pool, cold_home_machine_lane,
    cold_home_next, cold_home_pool_fallback, cold_home_publish_result, cold_home_recheck_budget,
    cold_home_recheck_lease, cold_home_runtime_evidence,
    cold_home_recover_pool, cold_home_release_guard, cold_home_warm_pool,
    confirm_cold_home_dispatch, prepare_cold_home_runtime, retain_home_observation, select_cold_home_journal,
    write_cold_home_progress, ColdHomeExecution, ColdHomeNext, ColdHomePreparation,
    ColdHomePoolSelection, ColdHomeReleaseStage, ColdHomeRuntimeRefusal, ColdHomeWrite,
    ColdHomeWriteRefusal,
};
use cma_sandbox_ops::worker::retry_rules::relative_create_retry;
use std::time::{Duration, SystemTime};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxStoreError};
use layer3_adapter::agent_sandbox::with_initial_native_home_readiness_recheck;
use layer3_adapter::RuntimeProvisionRequest;
use tokio::time::Instant;

#[path = "home/dispatch_ports.rs"]
mod dispatch;

use super::fenced_timeout::{OperationContext, PhaseBError};
use super::initial_runtime::InitialRuntimePurpose;
use super::native_create::{provider_failure, retry};
use super::support::funding_failure;
use super::{require_sandbox_provider_placement, SandboxWorker};
use crate::sandbox::home_native::INITIAL_CREATE_ASSIGNMENT;
use crate::sandbox::provision_pool_v2::ProvisionPoolV2Error;
use crate::store::MongoSandboxStore;

impl SandboxWorker {
    pub(super) fn initial_home_recheck_enabled(&self, sandbox: &Sandbox, attempt: u32) -> bool {
        cma_sandbox_ops::worker::retry::initial_home_recheck_enabled(
            sandbox,
            self.config.native_home_readiness_recheck_enabled,
            self.config.native_create_retry_enabled,
            attempt,
        )
    }

    pub(super) fn initial_native_retry_class(
        &self,
        sandbox: &Sandbox,
        attempt: u32,
    ) -> Option<&'static str> {
        cma_sandbox_ops::worker::retry::initial_native_retry_class(
            sandbox,
            self.config.native_create_retry_enabled,
            attempt,
        )
    }

    pub(super) fn cold_home_failure(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        observed: layer3_adapter::AdapterError,
        started: Instant,
    ) -> PhaseBError {
        use cma_sandbox_ops::worker::create_retry::{cold_home_failure, ColdHomeRetry};

        cold_home_failure(
            sandbox,
            observed,
            ColdHomeRetry {
                attempt: ctx.attempt,
                enabled: self.config.native_create_retry_enabled,
                delay: self.config.retry_delay,
                started,
            },
            |error| provider_failure(ctx, error),
        )
    }

    // formal: blocked — Gate the original cold allocation and run its chosen journal or plain path. | MongoDB and Adapter futures | cold_home_entry, cold_home_journal, cold_home_begin_result, cold_home_publish_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
    pub(in crate::sandbox) async fn bind_cold_runtime(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: Sandbox,
    ) -> Result<Option<Sandbox>, PhaseBError> {
        if !cold_home_entry(parent.runtime.as_ref()) {
            return Ok(None);
        }
        require_sandbox_provider_placement(ctx)?;
        let use_journal = store
            .has_journaled_cold_allocation(ctx)
            .await
            .map_err(|_| retry(ctx))?;
        // Home progress is saved only after this operation records its dispatch,
        // so a Home without the journaled marker has already chosen the plain one.
        let (try_journal, reservation) = select_cold_home_journal(
            use_journal,
            parent.lifecycle.home.is_some(),
            async {
                // Preview the exact Home reservation request and reuse it, so one
                // attempt observes the released image once.
                let selected = self
                    .cold_runtime_request(ctx, &parent, InitialRuntimePurpose::HomeReservation)
                    .await?;
                let supported = self
                    .dependencies
                    .adapter
                    .supports_journaled_create(&selected.0)
                    .await
                    .map_err(|error| provider_failure(ctx, error))?;
                Ok::<_, PhaseBError>((selected, supported))
            },
        )
        .await?;
        let journaled = confirm_cold_home_dispatch(
            try_journal,
            async { cold_home_write(store.begin_journaled_cold_create_allocation(ctx).await) },
            async { cold_home_write(store.begin_cold_create_allocation(ctx).await) },
        )
        .await
        .map_err(|refusal| cold_home_refusal(ctx, refusal))?;
        if journaled {
            let (allocation, journal) = store
                .create_allocation_journal(ctx)
                .map_err(|error| provider_failure(ctx, error))?;
            return layer3_adapter::create_allocation::with_allocation_dispatch(
                allocation,
                journal,
                Box::pin(self.bind_dispatched_cold_runtime(store, ctx, parent, true, reservation)),
            )
            .await
            .map(Some);
        }
        Box::pin(self.bind_dispatched_cold_runtime(store, ctx, parent, false, reservation))
            .await
            .map(Some)
    }

    // formal: open — Move the remaining allocation, release, retry and runtime binding decisions into Sandbox Ops.
    async fn bind_dispatched_cold_runtime(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        mut parent: Sandbox,
        journaled: bool,
        reservation: Option<(RuntimeProvisionRequest, bool)>,
    ) -> Result<Sandbox, PhaseBError> {
        let started = Instant::now();
        match cold_home_execution(
            parent.work.execution.as_ref(),
            parent.lifecycle.home.is_some(),
            self.config.execution,
        ) {
            ColdHomeExecution::Keep => {}
            ColdHomeExecution::Defer(configured) => parent.work.execution = Some(configured),
            ColdHomeExecution::Persist(configured) => {
                parent.work.execution = Some(configured);
                save_progress(store, ctx, &mut parent, None).await?;
            }
        }
        let adapter = self.dependencies.adapter.as_ref();
        let mut home_bound = false;
        if parent.lifecycle.home.is_none() {
            let policy = self.config.home_policy.clone().ok_or(PhaseBError::Fatal)?;
            let key = ctx.keys().supervisor_operation_key("home-allocation");
            let mut home = layer2_core::sandbox::SandboxHome {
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
            let (mut request, requires_current_release) = match reservation {
                Some(reserved) => reserved,
                None => {
                    self.cold_runtime_request(ctx, &parent, InitialRuntimePurpose::HomeReservation)
                        .await?
                }
            };
            request.native_canary_image = self
                .dependencies
                .store
                .canary_runtime_image(&parent)
                .await
                .map_err(|_| retry(ctx))?;
            if let Some(v2) = cold_home_warm_pool(
                self.warm_pool_v2.get(),
                request.native_canary_image.is_some(),
            ) {
                let mut guarded_pool_id = None;
                if cold_home_recover_pool(
                    ctx.attempt,
                    ctx.lease.op_fence,
                    ctx.lease.originating_fence(),
                ) {
                    use crate::store::V2ExecutingHomeRecovery;
                    match store
                        .read_executing_v2_home_recovery(ctx)
                        .await
                        .map_err(|_| retry(ctx))?
                    {
                        Some(V2ExecutingHomeRecovery::Detached(authority)) => {
                            parent.lifecycle.home =
                                Some(Box::new(layer2_core::sandbox::SandboxHome {
                                    request: authority.home_attachment.request,
                                    receipt: Some(authority.home_receipt),
                                    released: false,
                                    native_pool: None,
                                }));
                            save_progress(store, ctx, &mut parent, None).await?;
                            home_bound = true;
                        }
                        Some(V2ExecutingHomeRecovery::GuardedPool(pool_id)) => {
                            guarded_pool_id = Some(pool_id);
                        }
                        None => {}
                    }
                }
                if !home_bound {
                    // Warm Pool v2 has no canary lane. Fence the release before starting a
                    // fresh adoption, unless Txn-1 already guarded a pool before cutover.
                    if let Some((source, release)) = cold_home_release_guard(
                        self.config.released.as_ref(),
                        request.released.as_ref(),
                        requires_current_release,
                        ColdHomeReleaseStage::WarmAdoption {
                            has_guarded_pool: guarded_pool_id.is_some(),
                        },
                    ) {
                        if source.require_current(release).is_err() {
                            source.refresh_after_stale().await;
                            return Err(retry(ctx));
                        }
                    }
                    let image = request
                        .spec
                        .runtime_image
                        .clone()
                        .ok_or(PhaseBError::Fatal)?;
                    let machine = request
                        .released
                        .as_ref()
                        .and_then(|released| released.machine.as_deref());
                    let lane = if cold_home_machine_lane(machine, &image) {
                        layer2_core::warm_pool::WarmPoolLane::Machine
                    } else {
                        layer2_core::warm_pool::WarmPoolLane::Agent
                    };
                    require_sandbox_provider_placement(ctx)?;
                    home.request = adapter
                        .reserve_home_request(&request, &home.request)
                        .await
                        .map_err(|error| provider_failure(ctx, error))?;
                    home.validate(&parent.id).map_err(|_| PhaseBError::Fatal)?;
                    let mut v2_req = crate::sandbox::provision_pool_v2::ProvisionPoolV2Request {
                        ctx: ctx.clone(),
                        owner_id: parent.owner.clone(),
                        lane,
                        image,
                        isolation_profile_sha256: v2.default_isolation_profile_sha256.clone(),
                        home_volume_request: home.request.clone(),
                        capacity: request.spec.capacity,
                        custom_pool_id: None,
                        #[cfg(feature = "qualification-hooks")]
                        sandbox_name: parent.name.clone(),
                    };
                    require_sandbox_provider_placement(ctx)?;
                    let outcome = match cold_home_guarded_pool(guarded_pool_id) {
                        ColdHomePoolSelection::Guarded(pool_id) => {
                            v2_req.custom_pool_id = Some(pool_id);
                            crate::sandbox::provision_pool_v2::select_and_adopt_v2(v2, &v2_req)
                                .await
                                .map(Some)
                        }
                        ColdHomePoolSelection::Matching => {
                            v2_req.adopt_matching_pool(v2, adapter).await
                        }
                    }
                    .map_err(|error| {
                        tracing::warn!(
                            sandbox_id = parent.id.as_str(),
                            op_id = %ctx.lease.op_id,
                            op_fence = ctx.lease.op_fence,
                            %error,
                            "warm pool Sandbox Create could not allocate Home"
                        );
                        match error {
                            ProvisionPoolV2Error::CustodyLost => PhaseBError::CustodyLost,
                            ProvisionPoolV2Error::Retryable(_) => retry(ctx),
                            ProvisionPoolV2Error::Fatal(_) => PhaseBError::Fatal,
                        }
                    })?;
                    if let Some(outcome) = outcome {
                        tracing::debug!(
                            sandbox_id = parent.id.as_str(),
                            pool_id = %outcome.pool_id,
                            promoted = outcome.promoted_from_preparing,
                            k8s_sandbox = %outcome.authority.sandbox_name,
                            "warm pool v2 Op 1B claim and adopt succeeded"
                        );
                        parent.lifecycle.home = Some(Box::new(layer2_core::sandbox::SandboxHome {
                            request: outcome.authority.home_attachment.request,
                            receipt: Some(outcome.authority.home_receipt),
                            released: false,
                            native_pool: None,
                        }));
                        // Txn-2 has already durably bound the adopted pod to this Sandbox;
                        // do not reject `save_progress` on a concurrent release flip.
                        save_progress(store, ctx, &mut parent, None).await?;
                        home_bound = true;
                    } else {
                        let pools =
                            crate::store::warm_pools_v2::MongoWarmPoolV2Store::for_sandbox_store(
                                store,
                                &self.config.deployment_id,
                            );
                        cold_home_pool_fallback(pools.has_create_claim(parent.id.as_str()).await)
                            .map_err(|refusal| cold_home_refusal(ctx, refusal))?;
                    }
                }
            }
            if parent.lifecycle.home.is_none() {
                require_sandbox_provider_placement(ctx)?;
                let home = crate::sandbox::home_native::reserve(adapter, &request, home)
                    .await
                    .map_err(|error| provider_failure(ctx, error))?;
                let release = match cold_home_release_guard(
                    self.config.released.as_ref(),
                    request.released.as_ref(),
                    requires_current_release,
                    ColdHomeReleaseStage::ReservedHome {
                        has_canary: request.native_canary_image.is_some(),
                    },
                ) {
                    Some((source, release)) => {
                        if source.require_current(release).is_err() {
                            source.refresh_after_stale().await;
                            return Err(retry(ctx));
                        }
                        Some(release)
                    }
                    None => None,
                };
                parent.lifecycle.home = Some(Box::new(home));
                save_progress(store, ctx, &mut parent, release).await?;
            }
        }
        while !home_bound {
            let home = parent.lifecycle.home.as_deref().map(|home| ColdHomePreparation {
                has_pool: home.native_pool.is_some(),
                has_receipt: home.receipt.is_some(),
                released: home.released,
                scope: home.request.scope.as_ref(),
            });
            match cold_home_next(home) {
                ColdHomeNext::PrepareOriginal(scope) => {
                    // Rollback must be able to find the exact allocation even if prepare's
                    // reply never reaches a worker. Recheck the persisted route on takeover.
                    if !adapter
                        .home_volumes()
                        .is_some_and(|storage| storage.accepts_scope(scope))
                    {
                        return Err(PhaseBError::Fatal);
                    }
                    self.prepare_original_home(store, ctx, &mut parent, started)
                        .await?;
                    break;
                }
                ColdHomeNext::MissingScope => return Err(PhaseBError::Fatal),
                ColdHomeNext::Advance => {}
            }
            let recheck_deadline = if self.initial_home_recheck_enabled(&parent, ctx.attempt) {
                cold_home_recheck_deadline(store, ctx, &parent).await?
            } else {
                None
            };
            require_sandbox_provider_placement(ctx)?;
            let initial_create = self
                .initial_native_retry_class(&parent, ctx.attempt)
                .is_some();
            let advance = crate::sandbox::home::next_home(
                adapter,
                &parent.id,
                parent.lifecycle.home.as_deref(),
                None,
            );
            let Some(next) = with_initial_native_home_readiness_recheck(
                recheck_deadline,
                INITIAL_CREATE_ASSIGNMENT.scope(initial_create, advance),
            )
            .await
            .map_err(|error| self.cold_home_failure(&parent, ctx, error, started))?
            else {
                break;
            };
            home_bound = next.receipt.is_some();
            let previous = parent.lifecycle.home.replace(Box::new(next));
            if let Err(error) = save_progress(store, ctx, &mut parent, None).await {
                if !relative_create_retry(&error) {
                    return Err(error);
                }
                let current = store
                    .read_executing_create(ctx)
                    .await
                    .map_err(|_| retry(ctx))?
                    .ok_or(PhaseBError::CustodyLost)?;
                parent = retain_home_observation(parent, previous, current).ok_or(error)?;
                save_progress(store, ctx, &mut parent, None).await?;
            }
        }
        let mut request = self.cold_provision_request(ctx, &parent).await?;
        let (runtime_version, funded_until) = prepare_cold_home_runtime(
            request.spec.runtime_image.clone(),
            journaled,
            async {
                self.funding
                    .ensure_coverage(&parent, SystemTime::now())
                    .await
                    .map_err(|error| funding_failure(error).is_retryable())
            },
            async { cold_home_write(store.begin_journaled_cold_create_allocation(ctx).await) },
            async { cold_home_write(store.begin_cold_create_allocation(ctx).await) },
        )
        .await
        .map_err(|refusal| cold_home_runtime_refusal(ctx, refusal))?;
        request.funded_until = funded_until;
        require_sandbox_provider_placement(ctx)?;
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
        .map_err(|error| provider_failure(ctx, error))?;
        let status = cold_home_runtime_evidence(status)
            .map_err(|refusal| cold_home_runtime_refusal(ctx, refusal))?;
        parent.runtime = Some(RuntimeBinding {
            boot_id: Some(status.boot_id),
            runtime_id: handle.0,
            runtime_version,
            provision_generation: Some(ctx.runtime_generation),
            bound_at: layer2_core::now_rfc3339(),
        });
        parent.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
        save_progress(store, ctx, &mut parent, None).await?;
        Ok(parent)
    }
}

#[test]
fn a_home_observation_only_survives_an_activity_revision() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let mut before = MongoSandboxStore::retained_pause_fixture_sandbox();
    before.runtime = None;
    before.status = layer2_core::sandbox::SandboxStatus::Provisioning;
    let lease = ActiveOpLease::successor(
        None,
        format!("create:{}", before.id),
        MajorOpKind::ProvisionSandbox,
        "creator".into(),
        0,
    )
    .unwrap();
    before.hydrate_operation_lease(Some(lease.clone()));
    let mut observed = before.clone();
    observed.revision += 1;
    let allocated = observed.lifecycle.home.as_ref().unwrap().clone();
    before.lifecycle.home.as_mut().unwrap().receipt = None;
    let merge =
        |current| retain_home_observation(observed.clone(), before.lifecycle.home.clone(), current);
    assert!(merge(before.clone()).is_none());
    let mut admitted = before.clone();
    admitted.revision += 1;
    admitted.last_activity_at = "2099-01-01T00:00:00Z".into();
    admitted.updated_at.clone_from(&admitted.last_activity_at);
    let mut expected = admitted.clone();
    expected.lifecycle.home = Some(allocated);
    assert_eq!(merge(admitted.clone()), Some(expected));
    let mut changed = admitted.clone();
    changed.lifecycle.home = None;
    assert!(merge(changed).is_none());
    let mut changed = admitted.clone();
    changed.owner = layer2_core::SubjectId("new-owner".into());
    assert!(merge(changed).is_none());
    let mut changed = admitted.clone();
    changed.status = layer2_core::sandbox::SandboxStatus::Retiring;
    assert!(merge(changed).is_none());
    let mut successor = lease;
    successor.op_fence += 1;
    admitted.hydrate_operation_lease(Some(successor));
    assert!(merge(admitted).is_none());
}

async fn cold_home_recheck_deadline(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    parent: &Sandbox,
) -> Result<Option<Instant>, PhaseBError> {
    // Sample time before the read so the read's latency consumes the lease budget.
    let sampled_at = Instant::now();
    let now_ms = store
        .sandbox_phases("provisioning")
        .server_time_ms()
        .await
        .map_err(|_| retry(ctx))?;
    let current = store
        .read_executing_create(ctx)
        .await
        .map_err(|_| retry(ctx))?
        .ok_or(PhaseBError::CustodyLost)?;
    let lease = cold_home_recheck_lease(
        current.runtime.is_some(),
        &current.lifecycle.home,
        &parent.lifecycle.home,
        current.operation_lease(),
        PartialEq::eq,
    )
    .map_err(|refusal| cold_home_refusal(ctx, refusal))?;
    Ok(cold_home_recheck_budget(lease.lease_until_ms, lease.deadline_at_ms, now_ms)
        .and_then(|remaining| sampled_at.checked_add(Duration::from_millis(remaining))))
}

// formal: blocked — Pass the actual Store readback to the exact publication rule and bind its phase error. | MongoDB result and retry clock | cold_home_publish_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
fn confirmed_dispatch(
    ctx: &OperationContext,
    outcome: Result<TransitionOutcome, SandboxStoreError>,
) -> Result<(), PhaseBError> {
    cold_home_publish_result(cold_home_write(outcome))
        .map_err(|refusal| cold_home_refusal(ctx, refusal))
}

// formal: blocked — Expose every MongoDB transition variant and its driver error tag. | MongoDB result | cold_home_begin_result, cold_home_publish_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
fn cold_home_write(outcome: Result<TransitionOutcome, SandboxStoreError>) -> ColdHomeWrite {
    match outcome {
        Ok(TransitionOutcome::Applied) => ColdHomeWrite::Applied,
        Ok(TransitionOutcome::StaleFence) => ColdHomeWrite::StaleFence,
        Ok(TransitionOutcome::Superseded) => ColdHomeWrite::Superseded,
        Err(_) => ColdHomeWrite::StoreError,
    }
}

// formal: blocked — Bind the decided refusal to the original phase error or retry wake. | retry clock | cold_home_begin_result, cold_home_publish_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
fn cold_home_refusal(ctx: &OperationContext, refusal: ColdHomeWriteRefusal) -> PhaseBError {
    match refusal {
        ColdHomeWriteRefusal::CustodyLost => PhaseBError::CustodyLost,
        ColdHomeWriteRefusal::Retry => retry(ctx),
    }
}

// formal: blocked — Bind the proved runtime preparation refusal to the original phase error. | retry delay and Store error adapter | cold_home_runtime_funding, cold_home_runtime_evidence, cold_home_publish_result | home_worker::cold_home_runtime_funds_before_confirming_its_dispatch
fn cold_home_runtime_refusal(
    ctx: &OperationContext,
    refusal: ColdHomeRuntimeRefusal,
) -> PhaseBError {
    match refusal {
        ColdHomeRuntimeRefusal::Fatal => PhaseBError::Fatal,
        ColdHomeRuntimeRefusal::Retry => retry(ctx),
        ColdHomeRuntimeRefusal::Publish(write) => cold_home_refusal(ctx, write),
    }
}

// formal: blocked — Advance the local revision before the chosen MongoDB write. | MongoDB futures and wall clock | credential_revision, cold_home_progress_release, cold_home_publish_result | home_worker::cold_home_progress_uses_only_the_supplied_release
async fn save_progress(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    parent: &mut Sandbox,
    release: Option<&layer3_adapter::ReleasedRuntime>,
) -> Result<(), PhaseBError> {
    let revision = dispatch::advance_revision(parent)?;
    let parent = &*parent;
    write_cold_home_progress(
        release,
        async { cold_home_write(store.save_cold_create_progress(ctx, revision, parent).await) },
        |release| async move {
            cold_home_write(
                store
                    .save_cold_create_progress_against_release(ctx, revision, parent, release)
                    .await,
            )
        },
    )
    .await
    .map_err(|refusal| cold_home_refusal(ctx, refusal))
}
