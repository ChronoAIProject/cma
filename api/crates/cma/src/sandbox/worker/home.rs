//! Run cold Create allocation and Home progress under the admitted operation fence.

use std::time::{Duration, SystemTime};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use cma_operation_runner::fenced_timeout::provision_pre_post_rules::{
    provision_pre_post, DispatchAnswer, FundingClass, PrePostAction, PrePostObservation,
};
use cma_operation_runner::fenced_timeout::provision_reserved_home_release::{
    provision_reserved_home_release, ReservedHomeAction, ReservedHomeObservation,
};
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_allocation_action, provision_execution_entry, provision_home_merge,
    provision_home_recheck, provision_progress_write, provision_retained_warm_home,
    provision_warm_pool_entry, provision_warm_pool_selection, ProvisionAllocationAction,
    ProvisionAllocationObservation, ProvisionExecutionAction, ProvisionHomeMerge,
    ProvisionHomeMergeAction, ProvisionHomeRecheck, ProvisionHomeRecheckAction,
    ProvisionJournalWrite, ProvisionProgressAction, ProvisionProgressWrite,
    ProvisionRetainedWarmHome, ProvisionWarmHomeRecovery, ProvisionWarmPoolAction,
    ProvisionWarmPoolEntry, ProvisionWarmPoolObservation, ProvisionWarmPoolSelection,
};
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxStoreError};
use layer3_adapter::agent_sandbox::with_initial_native_home_readiness_recheck;
use layer3_adapter::RuntimeProvisionRequest;
use tokio::time::Instant;

#[path = "home/dispatch.rs"]
mod dispatch;

#[path = "home/runtime_binding.rs"]
mod runtime_binding;

use super::fenced_timeout::{OperationContext, PhaseBError};
use super::initial_runtime::InitialRuntimePurpose;
use super::native_create::{provider_failure, retry};
use super::{require_sandbox_provider_placement, SandboxWorker};
use crate::sandbox::funding::FundingError;
use crate::sandbox::home_native::INITIAL_CREATE_ASSIGNMENT;
use crate::sandbox::provision_pool_v2::ProvisionPoolV2Error;
use crate::store::MongoSandboxStore;

impl SandboxWorker {
    // formal: blocked — Execute the guarded cold allocation route. | MongoDB and provider effects | provision_allocation_action carries the original release preview. A preview error stops before the support read. A journal transport error retries before any plain dispatch. The post-Pod bind orders the exact status, binding and confirmed save. | sandbox::worker_tests::home_tests::preflight_takeover::failed_home_preflight_leaves_the_first_post_for_takeover, sandbox::worker::home::runtime_binding::tests::post_pod_status_refusals_skip_progress_and_stale_save_drops_the_binding
    pub(in crate::sandbox) async fn bind_cold_runtime(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: Sandbox,
    ) -> Result<Option<Sandbox>, PhaseBError> {
        use ProvisionAllocationAction as Action;
        use ProvisionAllocationObservation as Observation;

        let mut observed = Observation::RuntimeBound(parent.runtime.is_some());
        loop {
            observed = match provision_allocation_action(observed) {
                Action::ReuseBound => return Ok(None),
                Action::CheckPlacement => {
                    Observation::Placement(require_sandbox_provider_placement(ctx))
                }
                Action::ReadJournal => Observation::Journal(
                    store
                        .has_journaled_cold_allocation(ctx)
                        .await
                        .map_err(|_| retry(ctx)),
                    parent.lifecycle.home.is_some(),
                ),
                Action::Preview => {
                    let preview = self
                        .cold_runtime_request(ctx, &parent, InitialRuntimePurpose::HomeReservation)
                        .await?;
                    let supported = self
                        .dependencies
                        .adapter
                        .supports_journaled_create(&preview.0)
                        .await
                        .map_err(|error| provider_failure(ctx, error));
                    Observation::Preview(supported.map(|supported| (preview, supported)))
                }
                Action::BeginJournal(reservation) => {
                    let outcome = match store.begin_journaled_cold_create_allocation(ctx).await {
                        Ok(TransitionOutcome::Applied) => ProvisionJournalWrite::Applied,
                        Ok(TransitionOutcome::StaleFence | TransitionOutcome::Superseded) => {
                            ProvisionJournalWrite::Refused
                        }
                        Err(_) => ProvisionJournalWrite::Unavailable(retry(ctx)),
                    };
                    Observation::JournalWrite(reservation, outcome)
                }
                Action::ConfirmPlain(reservation) => Observation::PlainWrite(
                    reservation,
                    confirm_allocation_dispatch(store, ctx).await,
                ),
                Action::BindJournaled(reservation) => {
                    let (allocation, journal) = store
                        .create_allocation_journal(ctx)
                        .map_err(|error| provider_failure(ctx, error))?;
                    return layer3_adapter::create_allocation::with_allocation_dispatch(
                        allocation,
                        journal,
                        Box::pin(self.bind_dispatched_cold_runtime(
                            store,
                            ctx,
                            parent,
                            true,
                            reservation,
                        )),
                    )
                    .await
                    .map(Some);
                }
                Action::BindPlain(reservation) => {
                    return Box::pin(self.bind_dispatched_cold_runtime(
                        store,
                        ctx,
                        parent,
                        false,
                        reservation,
                    ))
                    .await
                    .map(Some);
                }
                Action::Refuse(error) => return Err(error),
            };
        }
    }

    // formal: blocked — Execute the admitted cold Home and provider allocation effects. | Retained Home, Mongo acknowledgement, funding and provider transport | The image precedes live coverage, the exact journal or plain dispatch acknowledgement precedes placement, and only accepted placement sends the original provider request; the exact result reaches the existing Runtime bind. provision_reserved_home_release orders ordinary placement, reservation and release-qualified save, or refresh before retry. | sandbox::worker_tests::home_tests::preflight_takeover::failed_home_preflight_leaves_the_first_post_for_takeover, sandbox::worker_tests::native_pool_tests::release_admission::missed_refresh_is_rejected_before_any_stale_allocation
    async fn bind_dispatched_cold_runtime(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        mut parent: Sandbox,
        journaled: bool,
        reservation: Option<(RuntimeProvisionRequest, bool)>,
    ) -> Result<Sandbox, PhaseBError> {
        let started = Instant::now();
        match provision_execution_entry(
            parent.work.execution,
            self.config.execution,
            parent.lifecycle.home.is_some(),
        ) {
            ProvisionExecutionAction::Keep(_) => {}
            ProvisionExecutionAction::Pin(execution, save) => {
                parent.work.execution = Some(execution);
                if save {
                    save_progress(store, ctx, &mut parent, None).await?;
                }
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
            let pool_route = provision_warm_pool_entry(ProvisionWarmPoolEntry {
                pool: self.warm_pool_v2.get(),
                canary: request.native_canary_image.is_some(),
                attempt: ctx.attempt,
                write_fence: ctx.lease.op_fence,
                origin_fence: ctx.lease.originating_fence(),
            });
            if let ProvisionWarmPoolAction::ReadOriginal(v2) | ProvisionWarmPoolAction::Fresh(v2) =
                pool_route
            {
                let mut guarded_pool_id = None;
                if matches!(pool_route, ProvisionWarmPoolAction::ReadOriginal(_)) {
                    use crate::store::V2ExecutingHomeRecovery;
                    let retained = store.read_executing_v2_home_recovery(ctx).await.map(|row| {
                        row.map(|row| match row {
                            V2ExecutingHomeRecovery::Detached(authority) => {
                                ProvisionRetainedWarmHome::Detached(authority)
                            }
                            V2ExecutingHomeRecovery::GuardedPool(pool) => {
                                ProvisionRetainedWarmHome::Guarded(pool)
                            }
                        })
                    });
                    match provision_retained_warm_home(retained).map_err(|_| retry(ctx))? {
                        ProvisionWarmHomeRecovery::SaveDetached(authority) => {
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
                        ProvisionWarmHomeRecovery::ReuseGuard(pool_id) => {
                            guarded_pool_id = Some(pool_id);
                        }
                        ProvisionWarmHomeRecovery::SelectFresh => {}
                    }
                }
                if !home_bound {
                    // Warm Pool v2 has no canary lane. Fence the release before starting a
                    // fresh adoption, unless Txn-1 already guarded a pool before cutover.
                    use ProvisionWarmPoolObservation as Observation;
                    use ProvisionWarmPoolSelection as Selection;
                    let selection =
                        provision_warm_pool_selection::<_, (), ()>(Observation::Select(
                            guarded_pool_id.as_deref(),
                            requires_current_release,
                            self.config.released.as_ref().zip(request.released.as_ref()),
                        ));
                    let guarded_pool = match selection {
                        Selection::Guarded(pool) => Some(pool),
                        Selection::CheckRelease((source, release)) => {
                            let observed = Observation::ReleaseCurrent(
                                source.require_current(release).is_ok(),
                            );
                            if matches!(
                                provision_warm_pool_selection::<(), (), ()>(observed),
                                Selection::RefreshRelease
                            ) {
                                source.refresh_after_stale().await;
                                return Err(retry(ctx));
                            }
                            None
                        }
                        Selection::Fresh => None,
                        _ => unreachable!("pool selection expects a release or retained guard"),
                    };
                    let image = request
                        .spec
                        .runtime_image
                        .clone()
                        .ok_or(PhaseBError::Fatal)?;
                    let lane = if request
                        .released
                        .as_ref()
                        .and_then(|released| released.machine.as_deref())
                        .is_some_and(|machine_img| machine_img == image)
                    {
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
                    let v2_req = crate::sandbox::provision_pool_v2::ProvisionPoolV2Request {
                        ctx: ctx.clone(),
                        owner_id: parent.owner.clone(),
                        lane,
                        image,
                        isolation_profile_sha256: v2.default_isolation_profile_sha256.clone(),
                        home_volume_request: home.request.clone(),
                        capacity: request.spec.capacity,
                        custom_pool_id: guarded_pool.map(str::to_owned),
                        #[cfg(feature = "qualification-hooks")]
                        sandbox_name: parent.name.clone(),
                    };
                    require_sandbox_provider_placement(ctx)?;
                    let outcome = if guarded_pool.is_some() {
                        crate::sandbox::provision_pool_v2::select_and_adopt_v2(v2, &v2_req)
                            .await
                            .map(Some)
                    } else {
                        v2_req.adopt_matching_pool(v2, adapter).await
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
                    });
                    let mut observed = Observation::Adopt(outcome);
                    loop {
                        observed = match provision_warm_pool_selection::<(), _, _>(observed) {
                            Selection::Save(outcome) => {
                                tracing::debug!(
                                    sandbox_id = parent.id.as_str(),
                                    pool_id = %outcome.pool_id,
                                    promoted = outcome.promoted_from_preparing,
                                    k8s_sandbox = %outcome.authority.sandbox_name,
                                    "warm pool v2 Op 1B claim and adopt succeeded"
                                );
                                parent.lifecycle.home =
                                    Some(Box::new(layer2_core::sandbox::SandboxHome {
                                        request: outcome.authority.home_attachment.request,
                                        receipt: Some(outcome.authority.home_receipt),
                                        released: false,
                                        native_pool: None,
                                    }));
                                // Txn-2 has already durably bound the adopted pod to this Sandbox;
                                // do not reject `save_progress` on a concurrent release flip.
                                save_progress(store, ctx, &mut parent, None).await?;
                                home_bound = true;
                                break;
                            }
                            Selection::ReadOpenClaim => {
                                let pools =
                            crate::store::warm_pools_v2::MongoWarmPoolV2Store::for_sandbox_store(
                                store,
                                &self.config.deployment_id,
                            );
                                Observation::OpenClaim(
                                    pools
                                        .has_create_claim(parent.id.as_str())
                                        .await
                                        .map_err(|_| retry(ctx)),
                                )
                            }
                            Selection::OrdinaryHome => break,
                            Selection::Retry => return Err(retry(ctx)),
                            Selection::Refuse(error) => return Err(error),
                            _ => unreachable!("pool adoption expects a Home or Claim observation"),
                        };
                    }
                }
            }
            // The ordinary reservation keeps placement, release validation and the durable write in that order.
            let mut observed = ReservedHomeObservation::Start {
                has_home: parent.lifecycle.home.is_some(),
                request: home,
            };
            loop {
                observed = match provision_reserved_home_release(observed) {
                    ReservedHomeAction::Keep => break,
                    ReservedHomeAction::CheckPlacement(home) => ReservedHomeObservation::Placement(
                        home,
                        require_sandbox_provider_placement(ctx),
                    ),
                    ReservedHomeAction::Reserve(home) => ReservedHomeObservation::Reserved {
                        home: crate::sandbox::home_native::reserve(adapter, &request, home)
                            .await
                            .map_err(|error| provider_failure(ctx, error)),
                        requires_current: requires_current_release,
                        canary: request.native_canary_image.as_ref(),
                        source: self.config.released.as_ref(),
                        release: request.released.as_ref(),
                    },
                    ReservedHomeAction::CheckCurrent(home, source, release) => {
                        ReservedHomeObservation::Current {
                            home,
                            source,
                            release,
                            result: source.require_current(release),
                        }
                    }
                    ReservedHomeAction::Refresh(source) => {
                        source.refresh_after_stale().await;
                        return Err(retry(ctx));
                    }
                    ReservedHomeAction::Save(home, release) => {
                        parent.lifecycle.home = Some(Box::new(home));
                        save_progress(store, ctx, &mut parent, release).await?;
                        break;
                    }
                    ReservedHomeAction::Refuse(error) => return Err(error),
                };
            }
        }
        while !home_bound {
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
                self.prepare_original_home(store, ctx, &mut parent, started)
                    .await?;
                break;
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
                if !matches!(error, PhaseBError::RetryAfter(_)) {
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
        let runtime_version = match provision_pre_post::<(), ()>(
            PrePostObservation::Image(request.spec.runtime_image.as_deref()),
            ctx.attempt,
        ) {
            PrePostAction::Fund { image } => image.to_owned(),
            PrePostAction::Fatal => return Err(PhaseBError::Fatal),
            _ => unreachable!("the pinned image decides funding admission"),
        };
        let coverage = self
            .funding
            .ensure_coverage(&parent, SystemTime::now())
            .await
            .map_err(|error| match error {
                FundingError::Conflict => FundingClass::Conflict,
                FundingError::NotFound => FundingClass::NotFound,
                FundingError::RateLimited(_) => FundingClass::RateLimited,
                FundingError::Retryable(_) => FundingClass::Retryable,
                FundingError::NotEnrolled => FundingClass::NotEnrolled,
                FundingError::Unfunded(_) => FundingClass::Unfunded,
                FundingError::Invalid(_) => FundingClass::Invalid,
            });
        let acknowledged = match provision_pre_post::<(), ()>(
            PrePostObservation::Coverage {
                journaled,
                result: coverage,
            },
            ctx.attempt,
        ) {
            PrePostAction::BeginJournaled { covered } => {
                request.funded_until = covered;
                store.begin_journaled_cold_create_allocation(ctx).await
            }
            PrePostAction::BeginPlain { covered } => {
                request.funded_until = covered;
                store.begin_cold_create_allocation(ctx).await
            }
            PrePostAction::Fatal => return Err(PhaseBError::Fatal),
            PrePostAction::RetryAfterMillis(delay) => {
                return Err(PhaseBError::RetryAfter(Duration::from_millis(delay)));
            }
            _ => unreachable!("funding decides the exact dispatch route"),
        };
        let answer = match acknowledged {
            Ok(TransitionOutcome::Applied) => DispatchAnswer::Applied,
            Ok(TransitionOutcome::StaleFence) => DispatchAnswer::StaleFence,
            Ok(TransitionOutcome::Superseded) => DispatchAnswer::Superseded,
            Err(_) => DispatchAnswer::StoreError,
        };
        match provision_pre_post::<(), ()>(PrePostObservation::Acknowledgement(answer), ctx.attempt)
        {
            PrePostAction::Place => {}
            PrePostAction::CustodyLost => return Err(PhaseBError::CustodyLost),
            PrePostAction::RetryAfterMillis(delay) => {
                return Err(PhaseBError::RetryAfter(Duration::from_millis(delay)));
            }
            _ => unreachable!("the dispatch acknowledgement decides placement"),
        }
        let placement = require_sandbox_provider_placement(ctx);
        match provision_pre_post::<(), ()>(
            PrePostObservation::Placement(placement.is_ok()),
            ctx.attempt,
        ) {
            PrePostAction::CallProvider => {}
            PrePostAction::CustodyLost => return Err(PhaseBError::CustodyLost),
            _ => unreachable!("placement authorizes only the original provider request"),
        }
        let provider_result = adapter.provision_runtime(&request).await;
        let handle =
            match provision_pre_post(PrePostObservation::Provider(provider_result), ctx.attempt) {
                PrePostAction::Returned(result) => {
                    result.map_err(|error| provider_failure(ctx, error))?
                }
                _ => unreachable!("the provider reply retains the original result"),
            };
        if self.config.provision_engine_enabled {
            use cma_operation_runner::fenced_timeout::provision_runtime_binding::bind_provision_runtime;

            let effects = runtime_binding::RuntimeBindingEffects {
                adapter,
                store,
                ctx,
            };
            return bind_provision_runtime(
                &effects,
                &request,
                handle,
                runtime_version,
                ctx.runtime_generation,
                parent,
            )
            .await;
        }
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
            bound_at: layer2_core::now_rfc3339(),
        });
        parent.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
        save_progress(store, ctx, &mut parent, None).await?;
        Ok(parent)
    }
}

// Admitting an early Agent advances the parent's activity timestamps and revision.
// Reuse this provider result only when the rest of its preimage is unchanged.
// formal: blocked — Reuse a native Home observation after concurrent Agent admission. | Full normalized Sandbox equality is a concrete model boundary. | provision_home_merge checks revision and activity order, then uses the result of the actual normalized comparison to carry the current parent. | sandbox::worker::home::a_home_observation_only_survives_an_activity_revision
fn retain_home_observation(
    mut observed: Sandbox,
    previous: Option<Box<layer2_core::sandbox::SandboxHome>>,
    current: Sandbox,
) -> Option<Sandbox> {
    let order = ProvisionHomeMerge::Order {
        observed_revision: observed.revision,
        current_revision: current.revision,
        observed_activity: &observed.last_activity_at,
        current_activity: &current.last_activity_at,
    };
    if !matches!(
        provision_home_merge::<()>(order),
        ProvisionHomeMergeAction::ComparePreimage
    ) {
        return None;
    }
    let home = std::mem::replace(&mut observed.lifecycle.home, previous);
    observed.revision = current.revision;
    observed.updated_at.clone_from(&current.updated_at);
    observed
        .last_activity_at
        .clone_from(&current.last_activity_at);
    let unchanged = observed == current;
    match provision_home_merge(ProvisionHomeMerge::Preimage { current, unchanged }) {
        ProvisionHomeMergeAction::Retain(mut current) => {
            current.lifecycle.home = home;
            Some(current)
        }
        _ => None,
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
    let mut regressed = admitted.clone();
    regressed.last_activity_at = "2000-01-01T00:00:00Z".into();
    let mut later_observation = observed.clone();
    later_observation.last_activity_at = admitted.last_activity_at.clone();
    assert!(
        retain_home_observation(later_observation, before.lifecycle.home.clone(), regressed,)
            .is_none()
    );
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

// formal: blocked — Sample and apply the retained native Home recheck deadline. | MongoDB, full retained Home equality, and monotonic clock conversion | provision_home_recheck orders the database clock, current parent and lease observations. | sandbox::worker_tests::home_tests::preflight_takeover::native_home_recheck_rejects_changed_home_before_setting_the_timer
pub(in crate::sandbox) async fn cold_home_recheck_deadline(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    parent: &Sandbox,
) -> Result<Option<Instant>, PhaseBError> {
    use ProvisionHomeRecheck as Observation;
    use ProvisionHomeRecheckAction as Action;
    // Sample time before the read so the read's latency consumes the lease budget.
    let sampled_at = Instant::now();
    let mut observed =
        Observation::Clock(store.sandbox_phases("provisioning").server_time_ms().await);
    loop {
        observed = match provision_home_recheck(observed) {
            Action::ReadParent(now_ms) => Observation::Parent(
                now_ms,
                store.read_executing_create(ctx).await.map(|row| {
                    row.map(|current| {
                        let bound = current.runtime.is_some();
                        let same_home = !bound && current.lifecycle.home == parent.lifecycle.home;
                        (current, bound, same_home)
                    })
                }),
            ),
            Action::ReadLease(current, now_ms) => Observation::Lease {
                now_ms,
                ends: current
                    .operation_lease()
                    .map(|lease| (lease.lease_until_ms, lease.deadline_at_ms)),
            },
            Action::SetTimer(remaining) => {
                return Ok(remaining.and_then(|remaining| {
                    sampled_at.checked_add(Duration::from_millis(remaining))
                }));
            }
            Action::RefuseRead(_) | Action::Retry => return Err(retry(ctx)),
            Action::LoseCustody => return Err(PhaseBError::CustodyLost),
        };
    }
}

async fn confirm_allocation_dispatch(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<(), PhaseBError> {
    confirmed_dispatch(ctx, store.begin_cold_create_allocation(ctx).await)
}

// formal: blocked — Map actual Store outcomes onto the three numbered progress decisions. | MongoDB result type | provision_progress_write keeps applied, stale fence, superseded and transport observations distinct before choosing the worker response. | sandbox::worker_tests::home_tests::preflight_takeover::failed_home_preflight_leaves_the_first_post_for_takeover
fn confirmed_dispatch(
    ctx: &OperationContext,
    outcome: Result<TransitionOutcome, SandboxStoreError>,
) -> Result<(), PhaseBError> {
    let observed = match outcome {
        Ok(TransitionOutcome::Applied) => ProvisionProgressWrite::Applied,
        Ok(TransitionOutcome::StaleFence) => ProvisionProgressWrite::StaleFence,
        Ok(TransitionOutcome::Superseded) => ProvisionProgressWrite::Superseded,
        Err(_) => ProvisionProgressWrite::Unavailable,
    };
    match provision_progress_write(observed) {
        ProvisionProgressAction::Continue => Ok(()),
        ProvisionProgressAction::LoseCustody => Err(PhaseBError::CustodyLost),
        ProvisionProgressAction::Retry => Err(retry(ctx)),
    }
}

async fn save_progress(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    parent: &mut Sandbox,
    release: Option<&layer3_adapter::ReleasedRuntime>,
) -> Result<(), PhaseBError> {
    let revision = dispatch::advance_revision(parent)?;
    let outcome = match release {
        Some(release) => {
            store
                .save_cold_create_progress_against_release(ctx, revision, parent, release)
                .await
        }
        None => store.save_cold_create_progress(ctx, revision, parent).await,
    };
    confirmed_dispatch(ctx, outcome)
}
