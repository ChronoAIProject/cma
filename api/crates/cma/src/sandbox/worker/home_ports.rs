//! Compose the cold Create Home worker with the application Store and provider ports.

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
#[cfg(test)]
use cma_sandbox_ops::worker::home::retain_home_observation;
use cma_sandbox_ops::worker::{
    cold_home_worker::{self, ColdHomeAdopted, ColdHomePoolRequest, ColdHomePort},
    home::{cold_home_publish_result, ColdHomePoolSelection, ColdHomeWrite, ColdHomeWriteRefusal},
};
use layer2_core::sandbox::{ProvisioningExecution, Sandbox, SandboxHome, SandboxStoreError};
use layer3_adapter::{
    agent_sandbox::with_initial_native_home_readiness_recheck,
    create_allocation::{AllocationDispatchJournal, CreateAllocation},
    AdapterError, HomeVolumePolicy, ReleasedRuntime, ReleasedRuntimeSource,
    RuntimeProvisionRequest, SandboxAdapter,
};
use tokio::time::Instant;

#[path = "home/dispatch_ports.rs"]
mod dispatch;

use super::fenced_timeout::{OperationContext, PhaseBError};
use super::initial_runtime::InitialRuntimePurpose;
use super::native_create::{provider_failure, retry};
use super::support::funding_failure;
use super::{require_sandbox_provider_placement, SandboxWorker};
use crate::sandbox::{
    home_native::INITIAL_CREATE_ASSIGNMENT,
    provision_pool_v2::{self, ProvisionPoolV2Deps, ProvisionPoolV2Error, ProvisionPoolV2Request},
};
use crate::store::{MongoSandboxStore, V2ExecutingHomeRecovery};

impl SandboxWorker {
    // formal: core — Pass the actual retry configuration to the cold Create rule. | cma_sandbox_ops::worker::retry::initial_native_retry_class
    #[cfg(test)]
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

    // formal: blocked — Preserve the original provider failure and clock adapter. | Adapter errors and Tokio clock | cold_home_wake | retry_worker::cold_home_driver_keeps_the_original_failure_without_a_qualified_home
    fn cold_home_failure(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        observed: AdapterError,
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

    // formal: blocked — Adapt the exact worker, Store and admitted operation to the Cold Home driver. | MongoDB, Adapter and Tokio task locals | cold_home_journal, cold_home_runtime_dispatch | home_worker::cold_home_entry_keeps_the_selected_admission_order
    pub(in crate::sandbox) async fn bind_cold_runtime(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: Sandbox,
    ) -> Result<Option<Sandbox>, PhaseBError> {
        cold_home_worker::bind_cold_runtime(
            &ColdHomeEffects {
                worker: self,
                store,
                ctx,
            },
            parent,
        )
        .await
    }
}

struct ColdHomeEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
}

impl ColdHomePort for ColdHomeEffects<'_> {
    type Pool = Arc<ProvisionPoolV2Deps>;

    // formal: no decision — Borrow the original operation context.
    fn context(&self) -> &OperationContext {
        self.ctx
    }
    // formal: no decision — Borrow the configured provider port.
    fn adapter(&self) -> &dyn SandboxAdapter {
        self.worker.dependencies.adapter.as_ref()
    }
    // formal: no decision — Copy the configured execution.
    fn execution(&self) -> ProvisioningExecution {
        self.worker.config.execution
    }
    // formal: no decision — Borrow the configured Home policy.
    fn home_policy(&self) -> Option<&HomeVolumePolicy> {
        self.worker.config.home_policy.as_ref()
    }
    // formal: no decision — Borrow the installed Warm Pool.
    fn warm_pool(&self) -> Option<&Self::Pool> {
        self.worker.warm_pool_v2.get()
    }
    // formal: no decision — Borrow the configured release authority.
    fn releases(&self) -> Option<&Arc<dyn ReleasedRuntimeSource>> {
        self.worker.config.released.as_ref()
    }
    // formal: no decision — Return the configured Home readiness flag.
    fn readiness_recheck_enabled(&self) -> bool {
        self.worker.config.native_home_readiness_recheck_enabled
    }
    // formal: no decision — Return the configured retry flag.
    fn native_retry_enabled(&self) -> bool {
        self.worker.config.native_create_retry_enabled
    }
    // formal: no decision — Return the configured retry delay.
    fn retry_delay(&self) -> Duration {
        self.worker.config.retry_delay
    }
    // formal: blocked — Preserve the original receiver placement qualification. | placement | receiver_grant_placement_matches | receiver_incarnation::standalone_execution_keeps_renewal_and_dispatch_results
    fn check_placement(&self) -> Result<(), PhaseBError> {
        require_sandbox_provider_placement(self.ctx)
    }
    // formal: no decision — Pass the unchanged operation context to the local CMA retry adapter.
    fn retry(&self) -> PhaseBError {
        retry(self.ctx)
    }
    // formal: blocked — Bind the original provider error to its existing phase disposition. | Adapter error | create_failure | retry_worker::cold_home_driver_keeps_the_original_failure_without_a_qualified_home
    fn provider_failure(&self, error: AdapterError) -> PhaseBError {
        provider_failure(self.ctx, error)
    }

    // formal: blocked — Read the committed cold allocation marker. | MongoDB | cold_home_journal | home_worker::cold_home_confirm_observes_only_the_selected_writes
    async fn has_journal(&self) -> Result<bool, PhaseBError> {
        self.store
            .has_journaled_cold_allocation(self.ctx)
            .await
            .map_err(|_| retry(self.ctx))
    }

    // formal: blocked — Read the original journal handle for this operation. | MongoDB journal | cold_home_journal | home_worker::cold_home_confirm_observes_only_the_selected_writes
    fn journal(
        &self,
    ) -> Result<(CreateAllocation, Arc<dyn AllocationDispatchJournal>), PhaseBError> {
        let (allocation, journal) = self
            .store
            .create_allocation_journal(self.ctx)
            .map_err(|error| provider_failure(self.ctx, error))?;
        Ok((allocation, journal))
    }

    // formal: blocked — Read the original reservation request and its release evidence. | configured release source | cold_home_journal | home_worker::cold_home_journal_previews_only_unassigned_homes
    async fn reservation(
        &self,
        parent: &Sandbox,
    ) -> Result<(RuntimeProvisionRequest, bool), PhaseBError> {
        self.worker
            .cold_runtime_request(self.ctx, parent, InitialRuntimePurpose::HomeReservation)
            .await
    }

    // formal: blocked — Read the original provisioning request. | configured release source | cold_home_runtime_evidence | home_worker::cold_home_runtime_funds_before_confirming_its_dispatch
    async fn provision_request(
        &self,
        parent: &Sandbox,
    ) -> Result<RuntimeProvisionRequest, PhaseBError> {
        self.worker.cold_provision_request(self.ctx, parent).await
    }

    // formal: blocked — Observe the original journaled Store confirmation. | MongoDB | cold_home_begin_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
    async fn begin_journaled(&self) -> ColdHomeWrite {
        cold_home_write(
            self.store
                .begin_journaled_cold_create_allocation(self.ctx)
                .await,
        )
    }

    // formal: blocked — Observe the original plain Store confirmation. | MongoDB | cold_home_publish_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
    async fn begin_plain(&self) -> ColdHomeWrite {
        cold_home_write(self.store.begin_cold_create_allocation(self.ctx).await)
    }

    // formal: blocked — Read the exact canary selection from Store. | MongoDB | cold_home_warm_pool | home_worker::cold_home_pool_recovery_keeps_original_fence
    async fn canary_image(
        &self,
        parent: &Sandbox,
    ) -> Result<Option<layer3_adapter::RuntimeImage>, PhaseBError> {
        self.worker
            .dependencies
            .store
            .canary_runtime_image(parent)
            .await
            .map_err(|_| retry(self.ctx))
    }

    // formal: blocked — Read original detached Home authority or guarded pool. | MongoDB | cold_home_recover_pool | home_worker::cold_home_pool_recovery_keeps_original_fence
    async fn recover_pool(&self) -> Result<Option<V2ExecutingHomeRecovery>, PhaseBError> {
        self.store
            .read_executing_v2_home_recovery(self.ctx)
            .await
            .map_err(|_| retry(self.ctx))
    }

    // formal: blocked — Run the selected guarded or matching adoption for the original request. | Warm Pool and diagnostics | cold_home_guarded_pool, cold_home_pool_fallback | home_worker::cold_home_pool_fallback_needs_no_guard_or_claim
    async fn adopt_pool(
        &self,
        v2: &Self::Pool,
        request: ColdHomePoolRequest<'_>,
    ) -> Result<Option<ColdHomeAdopted>, PhaseBError> {
        let parent = request.parent;
        let mut v2_req = ProvisionPoolV2Request {
            ctx: self.ctx.clone(),
            owner_id: parent.owner.clone(),
            lane: request.lane,
            image: request.image,
            isolation_profile_sha256: v2.default_isolation_profile_sha256.clone(),
            home_volume_request: request.home.clone(),
            capacity: request.capacity,
            custom_pool_id: None,
            #[cfg(feature = "qualification-hooks")]
            sandbox_name: parent.name.clone(),
        };
        let outcome = match request.selection {
            ColdHomePoolSelection::Guarded(pool_id) => {
                v2_req.custom_pool_id = Some(pool_id);
                provision_pool_v2::select_and_adopt_v2(v2, &v2_req)
                    .await
                    .map(Some)
            }
            ColdHomePoolSelection::Matching => v2_req.adopt_matching_pool(v2, self.adapter()).await,
        }
        .map_err(|error| {
            tracing::warn!(
                sandbox_id = parent.id.as_str(),
                op_id = %self.ctx.lease.op_id,
                op_fence = self.ctx.lease.op_fence,
                %error,
                "warm pool Sandbox Create could not allocate Home"
            );
            match error {
                ProvisionPoolV2Error::CustodyLost => PhaseBError::CustodyLost,
                ProvisionPoolV2Error::Retryable(_) => retry(self.ctx),
                ProvisionPoolV2Error::Fatal(_) => PhaseBError::Fatal,
            }
        })?;
        Ok(outcome.map(|outcome| {
            tracing::debug!(
                sandbox_id = parent.id.as_str(),
                pool_id = %outcome.pool_id,
                promoted = outcome.promoted_from_preparing,
                k8s_sandbox = %outcome.authority.sandbox_name,
                "warm pool v2 Op 1B claim and adopt succeeded"
            );
            ColdHomeAdopted {
                request: outcome.authority.home_attachment.request,
                receipt: outcome.authority.home_receipt,
            }
        }))
    }

    // formal: blocked — Read custody before the ordinary fallback. | MongoDB | cold_home_pool_fallback | home_worker::cold_home_pool_fallback_needs_no_guard_or_claim
    async fn has_create_claim(&self, parent: &Sandbox) -> Result<bool, ()> {
        let pools = crate::store::warm_pools_v2::MongoWarmPoolV2Store::for_sandbox_store(
            self.store,
            &self.worker.config.deployment_id,
        );
        pools
            .has_create_claim(parent.id.as_str())
            .await
            .map_err(|_| ())
    }

    // formal: blocked — Pass the original request to native Home reservation. | Adapter | cold_home_release_guard | home_worker::cold_home_release_keeps_the_original_source_and_value
    async fn reserve(
        &self,
        request: &RuntimeProvisionRequest,
        home: SandboxHome,
    ) -> Result<SandboxHome, PhaseBError> {
        crate::sandbox::home_native::reserve(self.adapter(), request, home)
            .await
            .map_err(|error| provider_failure(self.ctx, error))
    }

    // formal: blocked — Bind the original Home dispatch through the existing adapter. | MongoDB and Adapter | cold_home_receipt_action | home_worker::cold_home_dispatch_keeps_original_receipt_and_effect
    async fn prepare_original_home(
        &self,
        parent: &mut Sandbox,
        started: Instant,
    ) -> Result<(), PhaseBError> {
        self.worker
            .prepare_original_home(self.store, self.ctx, parent, started)
            .await
    }

    // formal: blocked — Advance the original Home under the existing task locals. | Adapter and Tokio task locals | cold_home_next, initial_home_recheck | home_worker::cold_home_preparation_keeps_original_scope
    async fn advance(
        &self,
        parent: &Sandbox,
        deadline: Option<Instant>,
        initial: bool,
    ) -> Result<Option<SandboxHome>, AdapterError> {
        let advance = crate::sandbox::home::next_home(
            self.adapter(),
            &parent.id,
            parent.lifecycle.home.as_deref(),
            None,
        );
        with_initial_native_home_readiness_recheck(
            deadline,
            INITIAL_CREATE_ASSIGNMENT.scope(initial, advance),
        )
        .await
    }

    // formal: blocked — Read the original phase clock. | MongoDB clock | cold_home_recheck_budget | home_worker::cold_home_readiness_reads_clock_before_qualified_lease
    async fn store_clock(&self) -> Result<i64, SandboxStoreError> {
        self.store
            .sandbox_phases("provisioning")
            .server_time_ms()
            .await
    }

    // formal: blocked — Read the original executing Create. | MongoDB | cold_home_readback | home_worker::cold_home_readiness_reads_clock_before_qualified_lease
    async fn readback(&self) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.store.read_executing_create(self.ctx).await
    }

    // formal: blocked — Read the original funding cutoff and classify the supplied error using its owner. | funding adapter and clock | cold_home_runtime_funding | home_worker::cold_home_runtime_funds_before_confirming_its_dispatch
    async fn funding(&self, parent: &Sandbox, now: SystemTime) -> Result<Option<u64>, bool> {
        self.worker
            .funding
            .ensure_coverage(parent, now)
            .await
            .map_err(|error| funding_failure(error).is_retryable())
    }

    // formal: blocked — Write the exact progress without a release fence. | MongoDB | cold_home_publish_result | home_worker::cold_home_progress_uses_only_the_supplied_release
    async fn save_plain(&self, revision: u64, parent: &Sandbox) -> ColdHomeWrite {
        cold_home_write(
            self.store
                .save_cold_create_progress(self.ctx, revision, parent)
                .await,
        )
    }

    // formal: blocked — Write the exact progress with its release fence. | MongoDB | cold_home_progress_release | home_worker::cold_home_progress_uses_only_the_supplied_release
    async fn save_release(
        &self,
        revision: u64,
        parent: &Sandbox,
        release: &ReleasedRuntime,
    ) -> ColdHomeWrite {
        cold_home_write(
            self.store
                .save_cold_create_progress_against_release(self.ctx, revision, parent, release)
                .await,
        )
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

// formal: blocked — Pass the actual Store readback to the exact publication rule and bind its phase error. | MongoDB result and retry delay | cold_home_publish_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
fn confirmed_dispatch(
    ctx: &OperationContext,
    outcome: Result<TransitionOutcome, SandboxStoreError>,
) -> Result<(), PhaseBError> {
    cold_home_publish_result(cold_home_write(outcome))
        .map_err(|refusal| cold_home_refusal(ctx, refusal))
}

// formal: blocked — Expose every MongoDB transition variant and its driver error tag. | MongoDB transition outcome and Store error | cold_home_begin_result, cold_home_publish_result | sandbox::worker::home::tests::raw_home_writes_keep_journal_and_plain_dispositions
fn cold_home_write(outcome: Result<TransitionOutcome, SandboxStoreError>) -> ColdHomeWrite {
    match outcome {
        Ok(TransitionOutcome::Applied) => ColdHomeWrite::Applied,
        Ok(TransitionOutcome::StaleFence) => ColdHomeWrite::StaleFence,
        Ok(TransitionOutcome::Superseded) => ColdHomeWrite::Superseded,
        Err(_) => ColdHomeWrite::StoreError,
    }
}

// formal: blocked — Bind the dispatch refusal to the original phase error. | retry delay | cold_home_publish_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
fn cold_home_refusal(ctx: &OperationContext, refusal: ColdHomeWriteRefusal) -> PhaseBError {
    match refusal {
        ColdHomeWriteRefusal::CustodyLost => PhaseBError::CustodyLost,
        ColdHomeWriteRefusal::Retry => retry(ctx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_sandbox_ops::worker::home::confirm_cold_home_dispatch;
    use std::{cell::Cell, future::ready};

    #[tokio::test]
    async fn raw_home_writes_keep_journal_and_plain_dispositions() {
        use ColdHomeWriteRefusal::{CustodyLost, Retry};
        use TransitionOutcome::{Applied, StaleFence, Superseded};

        for (outcome, journal, plain, needs_plain) in [
            (Ok(Applied), Ok(true), Ok(false), false),
            (Ok(StaleFence), Ok(false), Err(CustodyLost), true),
            (Ok(Superseded), Ok(false), Err(Retry), true),
            (Err(SandboxStoreError::Conflict), Err(Retry), Err(Retry), false),
        ] {
            let plain_polled = Cell::new(false);
            assert_eq!(
                confirm_cold_home_dispatch(true, ready(cold_home_write(outcome.clone())), async {
                    plain_polled.set(true);
                    cold_home_write(Ok(Applied))
                })
                .await,
                journal,
            );
            assert_eq!(plain_polled.get(), needs_plain);
            assert_eq!(
                confirm_cold_home_dispatch(
                    false,
                    async { panic!("plain dispatch must not read the journal") },
                    ready(cold_home_write(outcome)),
                )
                .await,
                plain,
            );
        }
    }
}
