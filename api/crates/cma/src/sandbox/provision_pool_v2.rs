//! Warm Pool v2 Op 1B provisioning path: zero-HTTP cache selection, cold miss
//! target creation, Txn-1 claim guard, single Layer-3 adopt, and Txn-2 detach.

use std::{sync::Arc, time::Duration};

use cma_pools::provision_route::{
    absent_pool_route, awaited_cold_pool, awaits_first_default, claim_refusal, failed_adoption,
    failed_detach_cleans_up, AbsentPoolRoute, AdoptionFailure, ClaimRefusal, FailedAdoption,
    StagedDefault,
};
use layer2_core::{
    warm_pool::{WarmPoolHolder, WarmPoolLane, WarmPoolPoint},
    SubjectId,
};
use layer3_adapter::{
    agent_sandbox::{unrestricted_isolation_profile_sha256, NativePoolSpec},
    AdapterError, HomeVolumeRequest, SandboxAdapter, SandboxCapacity,
};

use crate::{
    agent_manager::relay::WakeAfterCommit,
    sandbox::worker::fenced_timeout::OperationContext,
    store::warm_pools_v2::{
        adapter_contract::{
            CachedPoolView, ClaimAuthority, DetachedHomeAuthority, NativePoolControlV2Port,
            V2ClaimRequest,
        },
        layer3_bridge::cached_create_pool,
        Op1BClaimGuardInput, WarmPoolV2Store, WritablePoolShape,
    },
    warm_pools_v2::{
        cold::ColdPools, commit_events, failpoints, metrics::timed_txn,
        release_source::ReleaseDesiredSource,
    },
};

mod cold;
#[cfg(test)]
use cold::deterministic_cold_pool_id;
use cold::{
    await_cold_pool_ready, ensure_cold_pool_ready, hit_label, resolve_or_ensure_pool,
    wait_for_cached_pool,
};

const DEFAULT_COLD_WAIT_BUDGET: Duration = Duration::from_secs(15);
const DEFAULT_MAX_REROUTE_ATTEMPTS: usize = 3;

/// Runtime dependencies for Warm Pool v2 Op 1B sandbox selection and adoption.
#[derive(Clone)]
pub(crate) struct ProvisionPoolV2Deps {
    pub store: Arc<dyn WarmPoolV2Store>,
    pub adapter: Arc<dyn NativePoolControlV2Port>,
    pub wake: WakeAfterCommit,
    pub owner_member: String,
    pub deployment_id: String,
    pub allow_cold_fallback_activation: bool,
    pub cold_ready_wait_budget: Duration,
    pub max_reroute_attempts: usize,
    pub default_isolation_profile_sha256: String,
    pub cold_pools: Option<Arc<ColdPools>>,
    pub release_source: Option<Arc<dyn ReleaseDesiredSource>>,
}

impl ProvisionPoolV2Deps {
    pub(crate) fn new(
        store: Arc<dyn WarmPoolV2Store>,
        adapter: Arc<dyn NativePoolControlV2Port>,
        wake: WakeAfterCommit,
        owner_member: impl Into<String>,
        deployment_id: impl Into<String>,
    ) -> Self {
        Self {
            store,
            adapter,
            wake,
            owner_member: owner_member.into(),
            deployment_id: deployment_id.into(),
            allow_cold_fallback_activation: false,
            cold_ready_wait_budget: DEFAULT_COLD_WAIT_BUDGET,
            max_reroute_attempts: DEFAULT_MAX_REROUTE_ATTEMPTS,
            default_isolation_profile_sha256: unrestricted_isolation_profile_sha256(),
            cold_pools: None,
            release_source: None,
        }
    }

    pub(crate) fn with_cold_pools(
        mut self,
        cold_pools: Arc<ColdPools>,
        isolation_profile_sha256: String,
    ) -> Self {
        self.cold_pools = Some(cold_pools);
        self.default_isolation_profile_sha256 = isolation_profile_sha256;
        self
    }

    pub(crate) fn with_release_source(mut self, source: Arc<dyn ReleaseDesiredSource>) -> Self {
        self.release_source = Some(source);
        self
    }
}

/// Caller-supplied sandbox provision intent under a live `alv2` `OperationContext`.
#[derive(Debug, Clone)]
pub(crate) struct ProvisionPoolV2Request {
    pub ctx: OperationContext,
    pub owner_id: SubjectId,
    pub lane: WarmPoolLane,
    pub image: String,
    pub capacity: SandboxCapacity,
    pub isolation_profile_sha256: String,
    pub home_volume_request: HomeVolumeRequest,
    pub custom_pool_id: Option<String>,
    /// Qualification correlates an Op 1B Idempotency-Key through the Sandbox name.
    #[cfg(feature = "qualification-hooks")]
    pub sandbox_name: String,
}

impl ProvisionPoolV2Request {
    /// Bind a direct Create to the durable WPv2 definition for its full admitted shape.
    // formal: blocked — Follow the route that the rules give for the exact shape of this Create. | async store and provider traits | cma_pools::provision_route::{awaited_cold_pool, awaits_first_default, absent_pool_route} decide, and every route has its own arm. | sandbox::provision_pool_v2::tests::matching_pool_leaves_legacy_and_unprovided_native_homes_to_the_caller
    pub(crate) async fn adopt_matching_pool(
        mut self,
        deps: &ProvisionPoolV2Deps,
        adapter: &dyn SandboxAdapter,
    ) -> Result<Option<ProvisionPoolV2Outcome>, ProvisionPoolV2Error> {
        if !self.home_volume_request.policy.is_native_vct() {
            return Ok(None);
        }
        let pool_control = adapter
            .native_pools_for_home(&self.home_volume_request)
            .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?;
        let Some(pool_control) = pool_control else {
            return Ok(None);
        };
        let plan = pool_control
            .plan(&NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: layer3_adapter::released_image(self.image.clone()),
                cpu_millis: self.capacity.cpu_millis,
                memory_mib: self.capacity.memory_mib,
                home: self.home_volume_request.policy.clone(),
            })
            .map_err(|error| ProvisionPoolV2Error::Fatal(error.to_string()))?;
        match deps
            .store
            .resolve_writable_pool_for_shape(self.lane, &plan)
            .await
            .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?
        {
            WritablePoolShape::Live { pool_id, active } => {
                let cold = awaited_cold_pool(active, deps.cold_pools.as_ref());
                let initial = if let Some(cold) = cold {
                    Some(await_cold_pool_ready(deps, &self, cold, &pool_id).await?)
                } else if deps.adapter.get_cached(&pool_id).is_none() {
                    let view = wait_for_cached_pool(deps, &self, &pool_id).await?;
                    let label = hit_label(&view, true);
                    Some((view, label))
                } else {
                    None
                };
                self.custom_pool_id = Some(pool_id);
                select_and_adopt_with_initial(deps, &self, initial)
                    .await
                    .map(Some)
            }
            WritablePoolShape::Transitioning => Err(ProvisionPoolV2Error::Retryable(
                "warm pool generation for requested shape is draining/removing".into(),
            )),
            WritablePoolShape::Absent { next_generation } => {
                // Only a never-configured lane may wait for CD bootstrap. A disabled
                // selection or an earlier immutable Agent shape provisions cold.
                let release = deps
                    .store
                    .get_lane_release(self.lane)
                    .await
                    .map_err(|e| ProvisionPoolV2Error::Retryable(e.to_string()))?;
                let first_default = awaits_first_default(
                    release
                        .as_ref()
                        .map(|doc| doc.release.active_default_pool_id.as_deref()),
                );
                let desired = match deps.release_source.as_ref().filter(|_| first_default) {
                    Some(source) => source
                        .desired_for_lane(self.lane)
                        .await
                        .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?,
                    None => None,
                };
                let staged = desired.map(|desired| StagedDefault {
                    same_shape: plan.spec.same_logical_shape(&desired.configuration.spec),
                    same_pod_policy: plan.pod_policy == desired.configuration.pod_policy,
                });
                match absent_pool_route(staged, deps.cold_pools.as_ref(), next_generation) {
                    AbsentPoolRoute::AwaitDefault => {
                        deps.wake.lane_committed(self.lane);
                        Err(ProvisionPoolV2Error::Retryable(format!(
                            "lane `{}` default warm pool is not yet staged",
                            self.lane
                        )))
                    }
                    AbsentPoolRoute::CreateCold(cold) => {
                        record_select_outcome("cold_miss");
                        let next_spec = plan.spec.with_generation(next_generation);
                        let (view, label) =
                            ensure_cold_pool_ready(deps, &self, cold, &next_spec).await?;
                        self.custom_pool_id = Some(view.pool_id.clone());
                        select_and_adopt_with_initial(deps, &self, Some((view, label)))
                            .await
                            .map(Some)
                    }
                    AbsentPoolRoute::AwaitReplacement => Err(ProvisionPoolV2Error::Retryable(
                        "retired warm pool generation awaits WPv2 replacement".into(),
                    )),
                    AbsentPoolRoute::UseCached => {
                        let selected = cached_create_pool(
                            deps.adapter.as_ref(),
                            pool_control,
                            &self.image,
                            self.capacity,
                            &self.home_volume_request.policy,
                        )
                        .map_err(|error| ProvisionPoolV2Error::Fatal(error.to_string()))?;
                        let Some(selected) = selected else {
                            record_select_outcome("cold_miss");
                            return Ok(None);
                        };
                        self.custom_pool_id = Some(selected.pool_id);
                        select_and_adopt_v2(deps, &self).await.map(Some)
                    }
                }
            }
        }
    }
}

/// Successful Op 1B claim-and-adopt result with detached storage/runtime authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProvisionPoolV2Outcome {
    pub pool_id: String,
    pub authority: DetachedHomeAuthority,
    pub promoted_from_preparing: bool,
}

/// Failure classification returned to the Op 1B sandbox lifecycle worker.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ProvisionPoolV2Error {
    #[error("warm pool v2 provisioning deferred: {0}")]
    Retryable(String),
    #[error("sandbox operation custody lost during warm pool v2 provisioning")]
    CustodyLost,
    #[error("warm pool v2 provisioning failed permanently: {0}")]
    Fatal(String),
}

/// Execute the full Op 1B v2 path: cache select -> cold ensure -> Txn-1 -> Layer-3 adopt -> Txn-2.
pub(crate) async fn select_and_adopt_v2(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
) -> Result<ProvisionPoolV2Outcome, ProvisionPoolV2Error> {
    select_and_adopt_with_initial(deps, req, None).await
}

// formal: blocked — Claim a member, let the provider adopt it and detach it, and end each failure as its rule says. | async store and provider traits | cma_pools::provision_route::{claim_refusal, failed_adoption, failed_detach_cleans_up} decide, and every answer has its own arm. | sandbox::provision_pool_v2::tests::warm_hit_selects_from_cache_and_adopts_with_zero_cold_ensure
async fn select_and_adopt_with_initial(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
    mut initial: Option<(CachedPoolView, &'static str)>,
) -> Result<ProvisionPoolV2Outcome, ProvisionPoolV2Error> {
    if req.image.trim().is_empty() {
        return Err(ProvisionPoolV2Error::Fatal(
            "runtime image must not be empty".into(),
        ));
    }

    let max_attempts = deps.max_reroute_attempts.max(1);
    for attempt in 0..max_attempts {
        let (selected, outcome_label) = match initial.take() {
            Some(preselected) => preselected,
            None => resolve_or_ensure_pool(deps, req).await?,
        };

        let guard_input = Op1BClaimGuardInput {
            ctx: req.ctx.clone(),
            owner_id: req.owner_id.clone(),
            pool_id: selected.pool_id.clone(),
            allow_cold_fallback_activation: deps.allow_cold_fallback_activation,
            now_ms: now_ms(),
        };
        let select = deps.store.tx_select_pool_and_guard_claim(&guard_input);
        let receipt = match timed_txn("select_guard", select).await {
            Ok(receipt) => receipt,
            Err(error) => match claim_refusal(error.failure(), attempt, max_attempts) {
                ClaimRefusal::Reroute => {
                    record_select_outcome("reroute_draining");
                    continue;
                }
                ClaimRefusal::NotWritable(status) => {
                    record_select_outcome("pool_not_writable");
                    return Err(ProvisionPoolV2Error::Retryable(format!(
                        "selected pool `{}` is not writable ({status})",
                        selected.pool_id
                    )));
                }
                ClaimRefusal::CustodyLost => return Err(ProvisionPoolV2Error::CustodyLost),
                ClaimRefusal::Permanent(reason) => {
                    return Err(ProvisionPoolV2Error::Fatal(reason.to_owned()));
                }
                ClaimRefusal::Retry => {
                    return Err(ProvisionPoolV2Error::Retryable(error.to_string()));
                }
            },
        };

        commit_events::claim_guard_committed(req, &receipt, outcome_label, attempt);
        if receipt.promoted_from_preparing {
            deps.wake.lane_committed(req.lane);
            deps.wake.warm_pool_committed(&receipt.pool_id);
        }
        #[cfg(feature = "qualification-hooks")]
        let selectors = [
            receipt.claim_key.as_str(),
            req.ctx.sandbox_id.as_str(),
            req.sandbox_name.as_str(),
        ];
        #[cfg(not(feature = "qualification-hooks"))]
        let selectors = [receipt.claim_key.as_str(), req.ctx.sandbox_id.as_str()];
        // A held claim reports the identity its lease and debt record.
        let holder = WarmPoolHolder {
            op_id: Some(receipt.op_id.as_str()),
            op_fence: Some(receipt.op_fence),
            claim_name: Some(receipt.claim_name.as_str()),
            claim_uid: None,
            sandbox_id: Some(req.ctx.sandbox_id.as_str()),
            pool_id: Some(receipt.pool_id.as_str()),
        };
        failpoints::after_txn1(&*deps.store, &guard_input, &selectors, holder).await;

        let claim_req = V2ClaimRequest {
            wait_for_member_ready: false,
            sandbox_id: req.ctx.sandbox_id.as_str().to_owned(),
            pool_id: receipt.pool_id.clone(),
            template_name: selected.template_name.clone(),
            authority: ClaimAuthority {
                pool_id: receipt.pool_id.clone(),
                sandbox_id: req.ctx.sandbox_id.as_str().to_owned(),
                fence: layer3_adapter::agent_sandbox::V2ClaimFence {
                    op_id: receipt.op_id.clone(),
                    op_fence: receipt.op_fence,
                    claim_key: receipt.claim_key.clone(),
                    claim_name: receipt.claim_name.clone(),
                },
            },
            home_volume_request: req.home_volume_request.clone(),
            runtime_generation: req.ctx.runtime_generation,
        };

        let authority = match deps.adapter.claim_and_adopt_once(&claim_req).await {
            Ok(authority) => authority,
            Err(error) => {
                tracing::warn!(
                    sandbox_id = req.ctx.sandbox_id.as_str(),
                    pool_id = %receipt.pool_id,
                    op_fence = receipt.op_fence,
                    %error,
                    "warm pool claim and adoption failed"
                );
                let detail = match adoption_end(&error) {
                    FailedAdoption::CleanUp(detail) => detail,
                    FailedAdoption::KeepClaim => {
                        // Retry with the admitted Claim and its existing cleanup guard.
                        record_select_outcome("adopt_retry");
                        return Err(ProvisionPoolV2Error::Retryable(error.to_string()));
                    }
                };
                activate_abort_cleanup(deps, &receipt.debt_key, req.ctx.sandbox_id.as_str(), None)
                    .await;
                record_select_outcome("adopt_aborted");
                return Err(ProvisionPoolV2Error::Fatal(detail.to_owned()));
            }
        };

        // FP3 holds the adopted Claim, so its verified UID joins the hold.
        let adopted = WarmPoolHolder {
            claim_uid: Some(authority.claim_uid.as_str()),
            ..holder
        };
        failpoints::reach(WarmPoolPoint::AdoptBeforeTxn2, &selectors, adopted).await;
        let commit = deps.store.tx_commit_adoption_and_detach_with_wake(
            &receipt.claim_key,
            &receipt.debt_key,
            &req.ctx,
            &authority,
            now_ms(),
        );
        let committed = timed_txn("commit_adopt", commit)
            .await
            .inspect_err(|error| {
                tracing::warn!(
                    sandbox_id = req.ctx.sandbox_id.as_str(),
                    pool_id = %receipt.pool_id,
                    op_fence = receipt.op_fence,
                    claim_uid = %authority.claim_uid,
                    %error,
                    "warm pool adoption and detach transaction failed"
                );
            });
        match committed {
            Ok((decremented_pool_id, wake_reconciler)) => {
                commit_events::adoption_detach_committed(
                    req,
                    &receipt,
                    &authority,
                    outcome_label,
                    decremented_pool_id.as_deref(),
                );
                if wake_reconciler {
                    if let Some(pool_id) = decremented_pool_id {
                        deps.wake.warm_pool_committed(&pool_id);
                    }
                }
                record_select_outcome(outcome_label);
                return Ok(ProvisionPoolV2Outcome {
                    pool_id: receipt.pool_id,
                    authority,
                    promoted_from_preparing: receipt.promoted_from_preparing,
                });
            }
            Err(error) if failed_detach_cleans_up(error.failure()) => {
                activate_abort_cleanup(
                    deps,
                    &receipt.debt_key,
                    req.ctx.sandbox_id.as_str(),
                    Some(authority.sandbox_name.as_str()),
                )
                .await;
                return Err(ProvisionPoolV2Error::CustodyLost);
            }
            Err(error) => {
                // Replay can recover an uncertain commit or finish the guarded adoption.
                return Err(ProvisionPoolV2Error::Retryable(error.to_string()));
            }
        }
    }

    Err(ProvisionPoolV2Error::Retryable(
        "exhausted warm pool v2 selection reroute attempts".into(),
    ))
}

/// What a provider error means for the admitted claim.
// formal: blocked — Map every provider error to the tag that the rule reads, with its own text. | layer3_adapter::AdapterError | cma_pools::provision_route::failed_adoption compares the text and decides. | sandbox::provision_pool_v2::tests::only_a_closed_or_foreign_claim_is_cleaned_up
fn adoption_end(error: &AdapterError) -> FailedAdoption<'_> {
    use AdapterError as E;
    let failure = match error {
        E::OperationIdentityConflict(detail) => AdoptionFailure::IdentityConflict(detail),
        E::Rejected(detail) => AdoptionFailure::Rejected(detail),
        E::PromptNotWritten(_)
        | E::InputAuthorityUnavailable(_)
        | E::Unavailable(_)
        | E::DesktopStarting
        | E::DesktopFailed
        | E::NativeClaimNotReady(_)
        | E::InitializeWorkspaceDiscarded(_)
        | E::AdmittedSandboxSpecDrift
        | E::NativePoolConfigurationDrift
        | E::NativePoolBindingUidMismatch
        | E::NativePoolTargetWatermarkDrift
        | E::NativePoolTargetSuperseded
        | E::NativePoolDrainUnrecordedClaim
        | E::NativePoolDrainAttachedMember
        | E::NativePoolDefinitionAbsent { .. }
        | E::AccessRevoked
        | E::StaleFence { .. }
        | E::SkillUpgradeRefused(_)
        | E::RuntimeLedgerHold(_)
        | E::RuntimeStartupHold(_)
        | E::AtCapacity(_)
        | E::TransactionCleanupCapacityExhausted
        | E::RuntimeCapacity(_)
        | E::Unsupported(_)
        | E::RuntimeContractMismatch(_)
        | E::RuntimeTargetStartupExited(_) => AdoptionFailure::Other,
    };
    failed_adoption(
        failure,
        E::CREATE_DISPATCH_EXHAUSTED,
        E::CREATE_DISPATCH_REFUSED,
    )
}

fn record_select_outcome(outcome: &'static str) {
    metrics::counter!("cma_warm_pool_select_outcome_total", "outcome" => outcome).increment(1);
}

async fn activate_abort_cleanup(
    deps: &ProvisionPoolV2Deps,
    debt_key: &str,
    sandbox_id: &str,
    last_known_sandbox_name: Option<&str>,
) {
    let activate = deps.store.tx_activate_pool_claim_cleanup_on_abort(
        debt_key,
        last_known_sandbox_name,
        now_ms(),
    );
    let outcome = timed_txn("activate_cleanup", activate).await;
    cma_pools::abort_cleanup::activate_abort_cleanup(
        outcome,
        || deps.wake.outbox_committed(sandbox_id),
        |error| {
            tracing::warn!(
                debt_key,
                sandbox_id,
                %error,
                "failed to activate PoolClaimCleanup on abort; recovery sweep will reconcile"
            );
        },
    );
}

fn now_ms() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}

#[cfg(test)]
#[path = "provision_pool_v2_tests.rs"]
mod tests;
