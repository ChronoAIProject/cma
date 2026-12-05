//! Warm Pool v2 Op 1B provisioning path: zero-HTTP cache selection, cold miss
//! target creation, Txn-1 claim guard, single Layer-3 adopt, and Txn-2 detach.

use std::{sync::Arc, time::Duration};

use layer2_core::{
    operation_keys::ingress_payload_digest,
    warm_pool::{WarmPoolHolder, WarmPoolLane, WarmPoolMode, WarmPoolPoint},
    SubjectId,
};
use layer3_adapter::{
    agent_sandbox::{unrestricted_isolation_profile_sha256, NativePoolSpec},
    AdapterError, HomeVolumeRequest, SandboxAdapter, SandboxCapacity,
};
use tokio::time::Instant;

use crate::{
    agent_manager::relay::WakeAfterCommit,
    sandbox::worker::fenced_timeout::OperationContext,
    store::warm_pools_v2::{
        adapter_contract::{
            CachedPoolView, ClaimAuthority, DetachedHomeAuthority, NativePoolControlV2Port,
            V2ClaimRequest,
        },
        layer3_bridge::cached_create_pool,
        EnsureColdTargetInput, Op1BClaimGuardInput, WarmPoolV2Store, WarmPoolV2StoreError,
    },
    warm_pools_v2::{cold::ColdPools, commit_events, failpoints, metrics::timed_txn},
};

mod cleanup;
use cleanup::activate_abort_cleanup;

const DEFAULT_COLD_WAIT_BUDGET: Duration = Duration::from_secs(15);
const DEFAULT_MAX_REROUTE_ATTEMPTS: usize = 3;
const MAX_COLD_GENERATION_ATTEMPTS: u32 = 4;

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
    pub default_capacity: SandboxCapacity,
    pub cold_pools: Option<Arc<ColdPools>>,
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
            default_capacity: SandboxCapacity::default(),
            cold_pools: None,
        }
    }

    pub(crate) fn with_cold_pools(
        mut self,
        cold_pools: Arc<ColdPools>,
        isolation_profile_sha256: String,
        capacity: SandboxCapacity,
    ) -> Self {
        self.cold_pools = Some(cold_pools);
        self.default_isolation_profile_sha256 = isolation_profile_sha256;
        self.default_capacity = capacity;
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
    pub isolation_profile_sha256: String,
    pub home_volume_request: HomeVolumeRequest,
    pub custom_pool_id: Option<String>,
    /// Qualification correlates an Op 1B Idempotency-Key through the Sandbox name.
    #[cfg(feature = "qualification-hooks")]
    pub sandbox_name: String,
}

impl ProvisionPoolV2Request {
    /// Bind a direct Create to the cached definition for its full admitted shape.
    pub(crate) async fn adopt_matching_pool(
        mut self,
        deps: &ProvisionPoolV2Deps,
        adapter: &dyn SandboxAdapter,
        capacity: SandboxCapacity,
    ) -> Result<Option<ProvisionPoolV2Outcome>, ProvisionPoolV2Error> {
        let pool_control = adapter
            .native_pools_for_home(&self.home_volume_request)
            .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?;
        let Some(pool_control) = pool_control else {
            return Ok(None);
        };
        let plan = pool_control
            .plan(&NativePoolSpec {
                cold_canary: false, generation: 0,
                image: layer3_adapter::released_image(self.image.clone()),
                cpu_millis: capacity.cpu_millis,
                memory_mib: capacity.memory_mib,
                home: self.home_volume_request.policy.clone(),
            })
            .map_err(|error| ProvisionPoolV2Error::Fatal(error.to_string()))?;
        use crate::store::warm_pools_v2::WritablePoolShape;
        match deps
            .store
            .resolve_writable_pool_for_shape(self.lane, &plan)
            .await
            .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?
        {
            WritablePoolShape::Live { pool_id, .. } => {
                if deps.adapter.get_cached(&pool_id).is_none() {
                    return Err(ProvisionPoolV2Error::Retryable(format!(
                        "writable warm pool `{pool_id}` not yet observed in reflector cache"
                    )));
                }
                self.custom_pool_id = Some(pool_id);
                return select_and_adopt_v2(deps, &self).await.map(Some);
            }
            WritablePoolShape::Transitioning => {
                return Err(ProvisionPoolV2Error::Retryable(
                    "warm pool generation for requested shape is draining/removing".into(),
                ));
            }
            WritablePoolShape::Absent { next_generation } if next_generation > 0 => {
                // Earlier generation(s) retired in WPv2: never fall back to native gen-0 creation.
                let Some(cold) = &deps.cold_pools else {
                    return Err(ProvisionPoolV2Error::Retryable(
                        "retired warm pool generation awaits WPv2 replacement".into(),
                    ));
                };
                let next_spec = plan.spec.with_generation(next_generation);
                let record = cold
                    .ensure(&next_spec, self.lane, &deps.owner_member, now_ms())
                    .await
                    .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?;
                if !cold
                    .await_active(
                        &record.target.pool_id,
                        Instant::now() + deps.cold_ready_wait_budget,
                    )
                    .await
                    .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?
                {
                    return Err(ProvisionPoolV2Error::Retryable(format!(
                        "timed out waiting for replacement cold pool `{}`",
                        record.target.pool_id
                    )));
                }
                let _ = wait_for_cached_pool(deps, &self, &record.target.pool_id).await?;
                self.custom_pool_id = Some(record.target.pool_id);
                return select_and_adopt_v2(deps, &self).await.map(Some);
            }
            WritablePoolShape::Absent { .. } => {}
        }
        let selected = cached_create_pool(
            deps.adapter.as_ref(),
            pool_control,
            &self.image,
            capacity,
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

/// Derive a deterministic cold pool identifier for `(deployment, lane, image, isolation_profile, generation)`.
pub(crate) fn deterministic_cold_pool_id(
    deployment_id: &str,
    lane: WarmPoolLane,
    image: &str,
    isolation_profile_sha256: &str,
    generation: u32,
) -> String {
    let payload = format!(
        "cold-v2:{deployment_id}:{}:{image}:{isolation_profile_sha256}:{generation}",
        lane.as_str()
    );
    let digest = ingress_payload_digest(payload.as_bytes());
    format!("cold-{}-{}", lane.as_str(), &digest[..16])
}

/// Execute the full Op 1B v2 path: cache select -> cold ensure -> Txn-1 -> Layer-3 adopt -> Txn-2.
pub(crate) async fn select_and_adopt_v2(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
) -> Result<ProvisionPoolV2Outcome, ProvisionPoolV2Error> {
    if req.image.trim().is_empty() {
        return Err(ProvisionPoolV2Error::Fatal(
            "runtime image must not be empty".into(),
        ));
    }

    let max_attempts = deps.max_reroute_attempts.max(1);
    for attempt in 0..max_attempts {
        let (selected, outcome_label) = resolve_or_ensure_pool(deps, req).await?;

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
            Err(WarmPoolV2StoreError::NotWritable { .. }) if attempt + 1 < max_attempts => {
                record_select_outcome("reroute_draining");
                continue;
            }
            Err(WarmPoolV2StoreError::NotWritable { status }) => {
                record_select_outcome("pool_not_writable");
                return Err(ProvisionPoolV2Error::Retryable(format!(
                    "selected pool `{}` is not writable ({status})",
                    selected.pool_id
                )));
            }
            Err(WarmPoolV2StoreError::StaleFence | WarmPoolV2StoreError::Superseded) => {
                return Err(ProvisionPoolV2Error::CustodyLost);
            }
            Err(WarmPoolV2StoreError::Invalid(reason)) => {
                return Err(ProvisionPoolV2Error::Fatal(reason.to_owned()));
            }
            Err(error) => {
                return Err(ProvisionPoolV2Error::Retryable(error.to_string()));
            }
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
                return Err(match error {
                    AdapterError::OperationIdentityConflict(detail) => {
                        activate_abort_cleanup(
                            deps,
                            &receipt.debt_key,
                            req.ctx.sandbox_id.as_str(),
                            None,
                        )
                        .await;
                        record_select_outcome("adopt_aborted");
                        ProvisionPoolV2Error::Fatal(detail)
                    }
                    other => {
                        // Retry with the admitted Claim and its existing cleanup guard.
                        record_select_outcome("adopt_retry");
                        ProvisionPoolV2Error::Retryable(other.to_string())
                    }
                });
            }
        };

        // FP3 holds the adopted Claim, so its verified UID joins the hold.
        let adopted = WarmPoolHolder {
            claim_uid: Some(authority.claim_uid.as_str()),
            ..holder
        };
        failpoints::reach(WarmPoolPoint::AdoptBeforeTxn2, &selectors, adopted).await;
        let commit = deps.store.tx_commit_adoption_and_detach(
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
            Ok(decremented_pool_id) => {
                commit_events::adoption_detach_committed(
                    req,
                    &receipt,
                    &authority,
                    outcome_label,
                    decremented_pool_id.as_deref(),
                );
                if let Some(pool_id) = decremented_pool_id {
                    deps.wake.warm_pool_committed(&pool_id);
                }
                record_select_outcome(outcome_label);
                return Ok(ProvisionPoolV2Outcome {
                    pool_id: receipt.pool_id,
                    authority,
                    promoted_from_preparing: receipt.promoted_from_preparing,
                });
            }
            Err(WarmPoolV2StoreError::StaleFence | WarmPoolV2StoreError::Superseded) => {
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

async fn resolve_or_ensure_pool(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
) -> Result<(CachedPoolView, &'static str), ProvisionPoolV2Error> {
    if let Some(pool_id) = req.custom_pool_id.as_deref() {
        if let Some(view) = deps.adapter.get_cached(pool_id) {
            trace_cached_view(&view);
            cached_cold_definition(req, &view);
            let hit = classify_cached_hit(&view);
            return Ok((view, hit));
        }
        return Err(ProvisionPoolV2Error::Retryable(format!(
            "custom warm pool `{pool_id}` not yet observed in cache"
        )));
    }
    if let Some(view) = deps.adapter.select_cached(&req.image, Some(req.lane)) {
        trace_cached_view(&view);
        cached_cold_definition(req, &view);
        let hit = classify_cached_hit(&view);
        return Ok((view, hit));
    }

    // Cache miss -> PoolOp 3 on-demand zero-replica cold pool creation.
    record_select_outcome("cold_miss");
    if let Some(cold) = &deps.cold_pools {
        let spec = NativePoolSpec {
            cold_canary: false, generation: 0,
            image: layer3_adapter::released_image(req.image.clone()),
            cpu_millis: deps.default_capacity.cpu_millis,
            memory_mib: deps.default_capacity.memory_mib,
            home: req.home_volume_request.policy.clone(),
        };
        let record = cold
            .ensure(&spec, req.lane, &deps.owner_member, now_ms())
            .await
            .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?;
        let active = cold
            .await_active(
                &record.target.pool_id,
                Instant::now() + deps.cold_ready_wait_budget,
            )
            .await
            .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?;
        if !active {
            return Err(ProvisionPoolV2Error::Retryable(format!(
                "timed out waiting for cold pool `{}` to activate",
                record.target.pool_id
            )));
        }
        let view = wait_for_cached_pool(deps, req, &record.target.pool_id).await?;
        trace_cached_view(&view);
        return Ok((view, "cold_pool_created"));
    }
    let cold_pool_id = ensure_cold_target(deps, req).await?;
    deps.wake.warm_pool_committed(&cold_pool_id);

    let view = wait_for_cached_pool(deps, req, &cold_pool_id).await?;
    trace_cached_view(&view);
    Ok((view, "cold_pool_created"))
}

async fn ensure_cold_target(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
) -> Result<String, ProvisionPoolV2Error> {
    for generation in 0..MAX_COLD_GENERATION_ATTEMPTS {
        let pool_id = deterministic_cold_pool_id(
            &deps.deployment_id,
            req.lane,
            &req.image,
            &req.isolation_profile_sha256,
            generation,
        );
        let input = EnsureColdTargetInput {
            pool_id: pool_id.clone(),
            lane: req.lane,
            image: req.image.clone(),
            isolation_profile_sha256: req.isolation_profile_sha256.clone(),
            configuration: None,
            idle_ttl_ms: None,
            op_id: format!("cold-ensure:{}:{generation}", req.ctx.lease.op_id),
            owner_member: deps.owner_member.clone(),
            now_ms: now_ms(),
        };
        match timed_txn(
            "ensure_cold",
            deps.store.tx_ensure_on_demand_cold_target(&input),
        )
        .await
        {
            Ok(doc) => return Ok(doc.target.pool_id),
            Err(WarmPoolV2StoreError::NotWritable { .. }) => continue,
            Err(WarmPoolV2StoreError::Invalid(reason)) => {
                return Err(ProvisionPoolV2Error::Fatal(reason.to_owned()));
            }
            Err(error) => return Err(ProvisionPoolV2Error::Retryable(error.to_string())),
        }
    }
    Err(ProvisionPoolV2Error::Retryable(
        "could not allocate writable on-demand cold pool generation".into(),
    ))
}

/// Wait for this Create's cold pool definition; its first observation is its ready edge.
async fn wait_for_cached_pool(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
    pool_id: &str,
) -> Result<CachedPoolView, ProvisionPoolV2Error> {
    let mut watch_rx = deps.adapter.watch_changed();
    let deadline = Instant::now() + deps.cold_ready_wait_budget;
    loop {
        if let Some(view) = deps.adapter.get_cached(pool_id) {
            commit_events::cold_definition_ready(req, pool_id, &view, "awaited_definition");
            return Ok(view);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(ProvisionPoolV2Error::Retryable(format!(
                "timed out waiting for cold pool `{pool_id}` to appear in cache"
            )));
        }
        match tokio::time::timeout(deadline - now, watch_rx.changed()).await {
            Ok(Ok(())) => continue,
            Ok(Err(_)) | Err(_) => {
                return Err(ProvisionPoolV2Error::Retryable(format!(
                    "cold pool `{pool_id}` watch did not observe readiness before budget"
                )));
            }
        }
    }
}

fn trace_cached_view(view: &CachedPoolView) {
    tracing::debug!(
        pool_id = %view.pool_id,
        image = %view.image,
        lane = ?view.lane,
        spec_replicas = view.spec_replicas,
        ready_replicas = view.ready_replicas,
        op_fence = view.op_fence,
        observed_at_ms = view.observed_at_ms,
        "selected cached warm pool v2 target"
    );
}

/// A Create that selects an already visible cold pool observes its definition
/// at that selection, as a Create that waited for it does.
fn cached_cold_definition(req: &ProvisionPoolV2Request, view: &CachedPoolView) {
    if view.mode == WarmPoolMode::OnDemandCold {
        commit_events::cold_definition_ready(req, &view.pool_id, view, "cached_selection");
    }
}

fn classify_cached_hit(view: &CachedPoolView) -> &'static str {
    if view.ready_replicas > 0 {
        "warm_hit"
    } else if view.mode == WarmPoolMode::OnDemandCold {
        "cold_pool_hit"
    } else {
        "warm_empty_cold_create"
    }
}

fn record_select_outcome(outcome: &'static str) {
    metrics::counter!("cma_warm_pool_select_outcome_total", "outcome" => outcome).increment(1);
}

fn now_ms() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}

#[cfg(test)]
#[path = "provision_pool_v2_tests.rs"]
mod tests;
