use cma_pools::provision_route::{cold_refusal, pool_hit_label, ColdRefusal};
use layer2_core::{
    operation_keys::ingress_payload_digest,
    warm_pool::{WarmPoolLane, WarmPoolMode},
};
use layer3_adapter::agent_sandbox::NativePoolSpec;
use tokio::time::Instant;

use super::{
    now_ms, record_select_outcome, ProvisionPoolV2Deps, ProvisionPoolV2Error,
    ProvisionPoolV2Request,
};
use crate::{
    store::warm_pools_v2::{adapter_contract::CachedPoolView, EnsureColdTargetInput},
    warm_pools_v2::{cold::ColdPools, commit_events, metrics::timed_txn},
};

const MAX_COLD_GENERATION_ATTEMPTS: u32 = 4;

/// Derive a deterministic cold pool identifier for `(deployment, lane, image, isolation_profile, generation)`.
pub(super) fn deterministic_cold_pool_id(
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

pub(super) async fn resolve_or_ensure_pool(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
) -> Result<(CachedPoolView, &'static str), ProvisionPoolV2Error> {
    if let Some(pool_id) = req.custom_pool_id.as_deref() {
        if let Some(view) = deps.adapter.get_cached(pool_id) {
            trace_cached_view(&view);
            cached_cold_definition(req, &view);
            let hit = hit_label(&view, false);
            return Ok((view, hit));
        }
        return Err(ProvisionPoolV2Error::Retryable(format!(
            "custom warm pool `{pool_id}` not yet observed in cache"
        )));
    }
    if let Some(view) = deps.adapter.select_cached(&req.image, Some(req.lane)) {
        trace_cached_view(&view);
        cached_cold_definition(req, &view);
        let hit = hit_label(&view, false);
        return Ok((view, hit));
    }

    // Cache miss -> PoolOp 3 on-demand zero-replica cold pool creation.
    record_select_outcome("cold_miss");
    if let Some(cold) = &deps.cold_pools {
        let spec = NativePoolSpec {
            cold_canary: false,
            generation: 0,
            image: layer3_adapter::released_image(req.image.clone()),
            cpu_millis: req.capacity.cpu_millis,
            memory_mib: req.capacity.memory_mib,
            home: req.home_volume_request.policy.clone(),
        };
        let (view, _) = ensure_cold_pool_ready(deps, req, cold, &spec).await?;
        return Ok((view, "cold_pool_created"));
    }
    let cold_pool_id = ensure_cold_target(deps, req).await?;
    deps.wake.warm_pool_committed(&cold_pool_id);

    let view = wait_for_cached_pool(deps, req, &cold_pool_id).await?;
    trace_cached_view(&view);
    Ok((view, "cold_pool_created"))
}

/// Ensure a durable WPv2 on-demand cold target for `spec`, then wait until active and cached.
pub(super) async fn ensure_cold_pool_ready(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
    cold: &ColdPools,
    spec: &NativePoolSpec,
) -> Result<(CachedPoolView, &'static str), ProvisionPoolV2Error> {
    let record = cold
        .ensure(spec, req.lane, &deps.owner_member, now_ms())
        .await
        .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?;
    await_cold_pool_ready(deps, req, cold, &record.target.pool_id).await
}

/// Wait until `pool_id` activates in WPv2 and is observed in the local reflector cache.
pub(super) async fn await_cold_pool_ready(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
    cold: &ColdPools,
    pool_id: &str,
) -> Result<(CachedPoolView, &'static str), ProvisionPoolV2Error> {
    let active = cold
        .await_active(pool_id, Instant::now() + deps.cold_ready_wait_budget)
        .await
        .map_err(|error| ProvisionPoolV2Error::Retryable(error.to_string()))?;
    if !active {
        return Err(ProvisionPoolV2Error::Retryable(format!(
            "timed out waiting for cold pool `{pool_id}` to activate"
        )));
    }
    let view = wait_for_cached_pool(deps, req, pool_id).await?;
    trace_cached_view(&view);
    let label = hit_label(&view, true);
    Ok((view, label))
}

// formal: blocked — Ask the store for the cold definition of each generation in turn. | async store trait | cma_pools::provision_route::cold_refusal decides, and every answer has its own arm. | sandbox::provision_pool_v2::tests::cold_miss_ensures_target_and_waits_for_watch_notification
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
            pool_id,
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
            Err(error) => match cold_refusal(error.failure()) {
                ColdRefusal::NextGeneration => continue,
                ColdRefusal::Permanent(reason) => {
                    return Err(ProvisionPoolV2Error::Fatal(reason.to_owned()));
                }
                ColdRefusal::Retry => {
                    return Err(ProvisionPoolV2Error::Retryable(error.to_string()));
                }
            },
        }
    }
    Err(ProvisionPoolV2Error::Retryable(
        "could not allocate writable on-demand cold pool generation".into(),
    ))
}

/// Wait for this Create's pool definition; its first observation is its ready edge.
pub(super) async fn wait_for_cached_pool(
    deps: &ProvisionPoolV2Deps,
    req: &ProvisionPoolV2Request,
    pool_id: &str,
) -> Result<CachedPoolView, ProvisionPoolV2Error> {
    let mut watch_rx = deps.adapter.watch_changed();
    let deadline = Instant::now() + deps.cold_ready_wait_budget;
    loop {
        if let Some(view) = deps.adapter.get_cached(pool_id) {
            if view.mode == WarmPoolMode::OnDemandCold {
                commit_events::cold_definition_ready(req, pool_id, &view, "awaited_definition");
            }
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

/// The name of this choice in the metrics. `awaited` says that this Create waited for the pool.
// formal: no decision — Hand the ready members and the stored mode of the cached pool to cma_pools::provision_route::pool_hit_label, which decides.
pub(super) fn hit_label(view: &CachedPoolView, awaited: bool) -> &'static str {
    pool_hit_label(view.ready_replicas, view.mode, awaited)
}
