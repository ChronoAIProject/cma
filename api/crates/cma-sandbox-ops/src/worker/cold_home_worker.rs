//! Drive cold Create allocation and Home progress under the admitted operation fence.

use std::{
    future::Future,
    sync::Arc,
    time::{Duration, SystemTime},
};

use cma_core_store::sandbox_storage::V2ExecutingHomeRecovery;
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::{
    sandbox::{ProvisioningExecution, RuntimeBinding, Sandbox, SandboxHome, SandboxStoreError},
    warm_pool::WarmPoolLane,
};
use layer3_adapter::{
    create_allocation::{AllocationDispatchJournal, CreateAllocation},
    AdapterError, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, ReleasedRuntime,
    ReleasedRuntimeSource, RuntimeImage, RuntimeProvisionRequest, SandboxAdapter, SandboxCapacity,
};
use tokio::time::Instant;

use super::{
    cold_home_dispatch::{advance_cold_home_revision, cold_home_readiness_deadline},
    create_retry::{cold_home_failure, ColdHomeRetry},
    home::{
        cold_home_adoption, cold_home_advance, cold_home_entry, cold_home_execution,
        cold_home_guarded_pool, cold_home_machine_lane, cold_home_needs_reservation,
        cold_home_next, cold_home_pool_fallback, cold_home_pool_recovery, cold_home_readback,
        cold_home_recover_pool, cold_home_release_guard, cold_home_reservation,
        cold_home_runtime_dispatch, cold_home_runtime_evidence, cold_home_scope_result,
        cold_home_warm_pool, confirm_cold_home_dispatch, prepare_cold_home_runtime,
        retain_home_observation, select_cold_home_journal, write_cold_home_progress,
        ColdHomeAdoption, ColdHomeAdvance, ColdHomeExecution, ColdHomeNext, ColdHomePoolReadback,
        ColdHomePoolRecovery, ColdHomePoolSelection, ColdHomePreparation, ColdHomeReleaseStage,
        ColdHomeReservation, ColdHomeRuntimeDispatch, ColdHomeRuntimeRefusal, ColdHomeWrite,
        ColdHomeWriteRefusal,
    },
    retry::{initial_home_recheck_enabled, initial_native_retry_class},
    retry_rules::relative_create_retry,
};

pub type ColdHomePhaseError = cma_operation_runner::fenced_timeout::PhaseBError<Duration, Instant>;
use self::ColdHomePhaseError as PhaseBError;

/// Detached Home evidence returned by the original successful adoption.
pub struct ColdHomeAdopted {
    pub request: HomeVolumeRequest,
    pub receipt: HomeVolumeReceipt,
}

/// The exact evidence and route selected for one Warm Pool adoption.
pub struct ColdHomePoolRequest<'a> {
    pub parent: &'a Sandbox,
    pub selection: ColdHomePoolSelection<String>,
    pub lane: WarmPoolLane,
    pub image: String,
    pub capacity: SandboxCapacity,
    pub home: &'a HomeVolumeRequest,
}

/// Effects owned by the application, parameterized by the original operation.
pub trait ColdHomePort: Sync {
    type Pool: Sync;
    fn context(&self) -> &OperationContext;
    fn adapter(&self) -> &dyn SandboxAdapter;
    fn execution(&self) -> ProvisioningExecution;
    fn home_policy(&self) -> Option<&HomeVolumePolicy>;
    fn warm_pool(&self) -> Option<&Self::Pool>;
    fn releases(&self) -> Option<&Arc<dyn ReleasedRuntimeSource>>;
    fn readiness_recheck_enabled(&self) -> bool;
    fn native_retry_enabled(&self) -> bool;
    fn retry_delay(&self) -> Duration;
    fn check_placement(&self) -> Result<(), PhaseBError>;
    fn retry(&self) -> PhaseBError;
    fn provider_failure(&self, error: AdapterError) -> PhaseBError;

    fn has_journal(&self) -> impl Future<Output = Result<bool, PhaseBError>> + Send;
    fn journal(
        &self,
    ) -> Result<(CreateAllocation, Arc<dyn AllocationDispatchJournal>), PhaseBError>;
    fn reservation(
        &self,
        parent: &Sandbox,
    ) -> impl Future<Output = Result<(RuntimeProvisionRequest, bool), PhaseBError>> + Send;
    fn provision_request(
        &self,
        parent: &Sandbox,
    ) -> impl Future<Output = Result<RuntimeProvisionRequest, PhaseBError>> + Send;
    fn begin_journaled(&self) -> impl Future<Output = ColdHomeWrite> + Send;
    fn begin_plain(&self) -> impl Future<Output = ColdHomeWrite> + Send;
    fn canary_image(
        &self,
        parent: &Sandbox,
    ) -> impl Future<Output = Result<Option<RuntimeImage>, PhaseBError>> + Send;
    fn recover_pool(
        &self,
    ) -> impl Future<Output = Result<Option<V2ExecutingHomeRecovery>, PhaseBError>> + Send;
    fn adopt_pool(
        &self,
        pool: &Self::Pool,
        request: ColdHomePoolRequest<'_>,
    ) -> impl Future<Output = Result<Option<ColdHomeAdopted>, PhaseBError>> + Send;
    fn has_create_claim(&self, parent: &Sandbox) -> impl Future<Output = Result<bool, ()>> + Send;
    fn reserve(
        &self,
        request: &RuntimeProvisionRequest,
        home: SandboxHome,
    ) -> impl Future<Output = Result<SandboxHome, PhaseBError>> + Send;
    fn prepare_original_home(
        &self,
        parent: &mut Sandbox,
        started: Instant,
    ) -> impl Future<Output = Result<(), PhaseBError>> + Send;
    fn advance(
        &self,
        parent: &Sandbox,
        deadline: Option<Instant>,
        initial: bool,
    ) -> impl Future<Output = Result<Option<SandboxHome>, AdapterError>> + Send;
    fn store_clock(&self) -> impl Future<Output = Result<i64, SandboxStoreError>> + Send;
    fn readback(&self) -> impl Future<Output = Result<Option<Sandbox>, SandboxStoreError>> + Send;
    fn funding(
        &self,
        parent: &Sandbox,
        now: SystemTime,
    ) -> impl Future<Output = Result<Option<u64>, bool>> + Send;
    fn save_plain(
        &self,
        revision: u64,
        parent: &Sandbox,
    ) -> impl Future<Output = ColdHomeWrite> + Send;
    fn save_release(
        &self,
        revision: u64,
        parent: &Sandbox,
        release: &ReleasedRuntime,
    ) -> impl Future<Output = ColdHomeWrite> + Send;
}

// formal: blocked — Observe the original journal and capability before running the admitted cold Home sequence. | Store, Adapter and task-local journal | cold_home_entry, cold_home_journal, cold_home_begin_result, cold_home_publish_result | home_worker::cold_home_entry_keeps_the_selected_admission_order
pub async fn bind_cold_runtime(
    port: &impl ColdHomePort,
    parent: Sandbox,
) -> Result<Option<Sandbox>, PhaseBError> {
    if !cold_home_entry(parent.runtime.as_ref()) {
        return Ok(None);
    }
    port.check_placement()?;
    let use_journal = port.has_journal().await?;
    // Home progress is saved only after this operation records its dispatch,
    // so a Home without the journaled marker has already chosen the plain one.
    let (try_journal, reservation) =
        select_cold_home_journal(use_journal, parent.lifecycle.home.is_some(), async {
            // Preview the exact Home reservation request and reuse it, so one
            // attempt observes the released image once.
            let selected = port.reservation(&parent).await?;
            let supported = port
                .adapter()
                .supports_journaled_create(&selected.0)
                .await
                .map_err(|error| port.provider_failure(error))?;
            Ok::<_, PhaseBError>((selected, supported))
        })
        .await?;
    let journaled =
        confirm_cold_home_dispatch(try_journal, port.begin_journaled(), port.begin_plain())
            .await
            .map_err(|refusal| cold_home_refusal(port, refusal))?;
    if matches!(
        cold_home_runtime_dispatch(journaled),
        ColdHomeRuntimeDispatch::Journaled
    ) {
        let (allocation, journal) = port.journal()?;
        return layer3_adapter::create_allocation::with_allocation_dispatch(
            allocation,
            journal,
            Box::pin(bind_dispatched_cold_runtime(
                port,
                parent,
                true,
                reservation,
            )),
        )
        .await
        .map(Some);
    }
    Box::pin(bind_dispatched_cold_runtime(
        port,
        parent,
        false,
        reservation,
    ))
    .await
    .map(Some)
}

// formal: blocked — Apply the original Home admission, publication and retry decisions before provisioning its bound runtime. | Core Store V2ExecutingHomeRecovery, provider, funding and clock effects | cold_home_needs_reservation, cold_home_reservation, cold_home_pool_recovery, cold_home_release_guard, cold_home_adoption, cold_home_pool_fallback, cold_home_next, cold_home_scope_result, cold_home_advance, relative_create_retry, home_observation_matches, cold_home_runtime_dispatch | home_worker::cold_home_entry_keeps_the_selected_admission_order
async fn bind_dispatched_cold_runtime(
    port: &impl ColdHomePort,
    mut parent: Sandbox,
    journaled: bool,
    reservation: Option<(RuntimeProvisionRequest, bool)>,
) -> Result<Sandbox, PhaseBError> {
    let started = Instant::now();
    let ctx = port.context();
    match cold_home_execution(
        parent.work.execution.as_ref(),
        parent.lifecycle.home.is_some(),
        port.execution(),
    ) {
        ColdHomeExecution::Keep => {}
        ColdHomeExecution::Defer(configured) => parent.work.execution = Some(configured),
        ColdHomeExecution::Persist(configured) => {
            parent.work.execution = Some(configured);
            save_progress(port, &mut parent, None).await?;
        }
    }
    let adapter = port.adapter();
    let mut home_bound = false;
    if cold_home_needs_reservation(parent.lifecycle.home.as_deref()) {
        let policy = cold_home_runtime_evidence(port.home_policy().cloned())
            .map_err(|refusal| cold_home_runtime_refusal(port, refusal))?;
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
        let (mut request, requires_current_release) = match cold_home_reservation(reservation) {
            ColdHomeReservation::Keep(reserved) => reserved,
            ColdHomeReservation::Read => port.reservation(&parent).await?,
        };
        request.native_canary_image = port.canary_image(&parent).await?;
        if let Some(v2) =
            cold_home_warm_pool(port.warm_pool(), request.native_canary_image.is_some())
        {
            let recovered = if cold_home_recover_pool(
                ctx.attempt,
                ctx.lease.op_fence,
                ctx.lease.originating_fence(),
            ) {
                port.recover_pool().await?.map(|evidence| match evidence {
                    V2ExecutingHomeRecovery::Detached(authority) => {
                        ColdHomePoolReadback::Detached(authority)
                    }
                    V2ExecutingHomeRecovery::GuardedPool(pool_id) => {
                        ColdHomePoolReadback::Guarded(pool_id)
                    }
                })
            } else {
                None
            };
            match cold_home_pool_recovery(recovered) {
                ColdHomePoolRecovery::Detached(authority) => {
                    parent.lifecycle.home = Some(Box::new(SandboxHome {
                        request: authority.home_attachment.request,
                        receipt: Some(authority.home_receipt),
                        released: false,
                        native_pool: None,
                    }));
                    save_progress(port, &mut parent, None).await?;
                    home_bound = true;
                }
                ColdHomePoolRecovery::Adopt(guarded_pool_id) => {
                    // Warm Pool v2 has no canary lane. Fence the release before starting a
                    // fresh adoption, unless Txn-1 already guarded a pool before cutover.
                    if let Some((source, release)) = cold_home_release_guard(
                        port.releases(),
                        request.released.as_ref(),
                        requires_current_release,
                        ColdHomeReleaseStage::WarmAdoption {
                            has_guarded_pool: guarded_pool_id.is_some(),
                        },
                    ) {
                        if source.require_current(release).is_err() {
                            source.refresh_after_stale().await;
                            return Err(port.retry());
                        }
                    }
                    let image = cold_home_runtime_evidence(request.spec.runtime_image.clone())
                        .map_err(|refusal| cold_home_runtime_refusal(port, refusal))?;
                    let machine = request
                        .released
                        .as_ref()
                        .and_then(|released| released.machine.as_deref());
                    let lane = if cold_home_machine_lane(machine, &image) {
                        WarmPoolLane::Machine
                    } else {
                        WarmPoolLane::Agent
                    };
                    port.check_placement()?;
                    home.request = adapter
                        .reserve_home_request(&request, &home.request)
                        .await
                        .map_err(|error| port.provider_failure(error))?;
                    home.validate(&parent.id).map_err(|_| PhaseBError::Fatal)?;
                    port.check_placement()?;
                    let outcome = port
                        .adopt_pool(
                            v2,
                            ColdHomePoolRequest {
                                parent: &parent,
                                selection: cold_home_guarded_pool(guarded_pool_id),
                                lane,
                                image,
                                capacity: request.spec.capacity,
                                home: &home.request,
                            },
                        )
                        .await?;
                    match cold_home_adoption(outcome) {
                        ColdHomeAdoption::Publish(outcome) => {
                            parent.lifecycle.home = Some(Box::new(SandboxHome {
                                request: outcome.request,
                                receipt: Some(outcome.receipt),
                                released: false,
                                native_pool: None,
                            }));
                            // Txn-2 has already durably bound the adopted pod to this Sandbox;
                            // do not reject `save_progress` on a concurrent release flip.
                            save_progress(port, &mut parent, None).await?;
                            home_bound = true;
                        }
                        ColdHomeAdoption::ReadClaim => {
                            cold_home_pool_fallback(port.has_create_claim(&parent).await)
                                .map_err(|refusal| cold_home_refusal(port, refusal))?;
                        }
                    }
                }
            }
        }
        if cold_home_needs_reservation(parent.lifecycle.home.as_deref()) {
            port.check_placement()?;
            let home = port.reserve(&request, home).await?;
            let release = match cold_home_release_guard(
                port.releases(),
                request.released.as_ref(),
                requires_current_release,
                ColdHomeReleaseStage::ReservedHome {
                    has_canary: request.native_canary_image.is_some(),
                },
            ) {
                Some((source, release)) => {
                    if source.require_current(release).is_err() {
                        source.refresh_after_stale().await;
                        return Err(port.retry());
                    }
                    Some(release)
                }
                None => None,
            };
            parent.lifecycle.home = Some(Box::new(home));
            save_progress(port, &mut parent, release).await?;
        }
    }
    while !home_bound {
        let home = parent
            .lifecycle
            .home
            .as_deref()
            .map(|home| ColdHomePreparation {
                has_pool: home.native_pool.is_some(),
                has_receipt: home.receipt.is_some(),
                released: home.released,
                scope: home.request.scope.as_ref(),
            });
        match cold_home_next(home) {
            ColdHomeNext::PrepareOriginal(scope) => {
                // Rollback must be able to find the exact allocation even if prepare's
                // reply never reaches a worker. Recheck the persisted route on takeover.
                let accepted = adapter
                    .home_volumes()
                    .map(|storage| storage.accepts_scope(scope));
                cold_home_scope_result(accepted)
                    .map_err(|refusal| cold_home_runtime_refusal(port, refusal))?;
                port.prepare_original_home(&mut parent, started).await?;
                break;
            }
            ColdHomeNext::MissingScope => return Err(PhaseBError::Fatal),
            ColdHomeNext::Advance => {}
        }
        let recheck_deadline = if initial_home_recheck_enabled(
            &parent,
            port.readiness_recheck_enabled(),
            port.native_retry_enabled(),
            ctx.attempt,
        ) {
            cold_home_readiness_deadline(&parent, Instant::now, port.store_clock(), port.readback())
                .await
                .map_err(|refusal| cold_home_refusal(port, refusal))?
        } else {
            None
        };
        port.check_placement()?;
        let initial_create =
            initial_native_retry_class(&parent, port.native_retry_enabled(), ctx.attempt).is_some();
        let observed = port
            .advance(&parent, recheck_deadline, initial_create)
            .await
            .map_err(|error| {
                cold_home_failure(
                    &parent,
                    error,
                    ColdHomeRetry {
                        attempt: ctx.attempt,
                        enabled: port.native_retry_enabled(),
                        delay: port.retry_delay(),
                        started,
                    },
                    |error| port.provider_failure(error),
                )
            })?;
        let advance = cold_home_advance(observed.map(|home| {
            let has_receipt = home.receipt.is_some();
            (home, has_receipt)
        }));
        let next = match advance {
            ColdHomeAdvance::Finished => break,
            ColdHomeAdvance::PublishPending(home) => home,
            ColdHomeAdvance::PublishBound(home) => {
                home_bound = true;
                home
            }
        };
        let previous = parent.lifecycle.home.replace(Box::new(next));
        if let Err(error) = save_progress(port, &mut parent, None).await {
            if !relative_create_retry(&error) {
                return Err(error);
            }
            let current = cold_home_readback(port.readback().await)
                .map_err(|refusal| cold_home_refusal(port, refusal))?;
            parent = retain_home_observation(parent, previous, current).ok_or(error)?;
            save_progress(port, &mut parent, None).await?;
        }
    }
    let mut request = port.provision_request(&parent).await?;
    let (runtime_version, funded_until) = prepare_cold_home_runtime(
        request.spec.runtime_image.clone(),
        journaled,
        async { port.funding(&parent, SystemTime::now()).await },
        port.begin_journaled(),
        port.begin_plain(),
    )
    .await
    .map_err(|refusal| cold_home_runtime_refusal(port, refusal))?;
    request.funded_until = funded_until;
    port.check_placement()?;
    let handle = adapter
        .provision_runtime(&request)
        .await
        .map_err(|error| port.provider_failure(error))?;
    let status = crate::runtime_attachment::provisioned_runtime_status(
        adapter,
        &request.spec,
        &handle,
        request.generation,
    )
    .await
    .map_err(|error| port.provider_failure(error))?;
    let status = cold_home_runtime_evidence(status)
        .map_err(|refusal| cold_home_runtime_refusal(port, refusal))?;
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some(status.boot_id),
        runtime_id: handle.0,
        runtime_version,
        provision_generation: Some(ctx.runtime_generation),
        bound_at: layer2_core::now_rfc3339(),
    });
    parent.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
    save_progress(port, &mut parent, None).await?;
    Ok(parent)
}

// formal: blocked — Bind the custody or retry outcome to the original operation error. | application retry delay | cold_home_readback, cold_home_publish_result | home_worker::cold_home_readback_keeps_original_disposition
fn cold_home_refusal(port: &impl ColdHomePort, refusal: ColdHomeWriteRefusal) -> PhaseBError {
    match refusal {
        ColdHomeWriteRefusal::CustodyLost => PhaseBError::CustodyLost,
        ColdHomeWriteRefusal::Retry => port.retry(),
    }
}

// formal: blocked — Bind the proved runtime preparation refusal to the original phase error. | application retry delay | cold_home_runtime_funding, cold_home_runtime_evidence, cold_home_publish_result | home_worker::cold_home_runtime_funds_before_confirming_its_dispatch
fn cold_home_runtime_refusal(
    port: &impl ColdHomePort,
    refusal: ColdHomeRuntimeRefusal,
) -> PhaseBError {
    match refusal {
        ColdHomeRuntimeRefusal::Fatal => PhaseBError::Fatal,
        ColdHomeRuntimeRefusal::Retry => port.retry(),
        ColdHomeRuntimeRefusal::Publish(write) => cold_home_refusal(port, write),
    }
}

// formal: blocked — Advance the original revision and clock before polling the selected Store progress write. | wall clock and Store futures | credential_revision, cold_home_progress_release, cold_home_publish_result | home_worker::cold_home_progress_uses_only_the_supplied_release
async fn save_progress(
    port: &impl ColdHomePort,
    parent: &mut Sandbox,
    release: Option<&ReleasedRuntime>,
) -> Result<(), PhaseBError> {
    let revision = advance_cold_home_revision(
        &mut parent.revision,
        &mut parent.updated_at,
        layer2_core::now_rfc3339,
    )
    .ok_or(PhaseBError::Fatal)?;
    let parent = &*parent;
    write_cold_home_progress(release, port.save_plain(revision, parent), |release| {
        port.save_release(revision, parent, release)
    })
    .await
    .map_err(|refusal| cold_home_refusal(port, refusal))
}
