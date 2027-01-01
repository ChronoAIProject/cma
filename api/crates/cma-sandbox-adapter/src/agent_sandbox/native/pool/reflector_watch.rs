//! Layer 3 Watch publication into the existing native pool cache.

use kube::{Api, ResourceExt};
use serde::de::DeserializeOwned;
use std::{fmt::Debug, sync::Arc};
use tokio::sync::watch;

use super::reflector_cache::{
    CachedPoolView, PoolProjection, RawWatchState, SharedState, WatchKind,
};
use super::{discovery, model, static_netpol, AgentSandboxConfig};
use cma_sandbox_adapter::reflector_watch;
pub(super) use reflector_watch::{apply_definition_delta, WatchDelta};

// formal: blocked — Hold the same cache lock and publish the original delta before the next Watch observation. | Kubernetes Watch transport, Tokio and original publication callback | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
pub(super) async fn run_watch_loop<K, F>(
    api: Api<K>,
    selector: String,
    kind: WatchKind,
    shared: Arc<SharedState>,
    ready: Option<watch::Receiver<bool>>,
    shutdown: watch::Receiver<bool>,
    apply: F,
) where
    K: Clone + DeserializeOwned + Debug + ResourceExt + Send + 'static,
    F: Fn(&mut RawWatchState, WatchDelta<K>) + Send + 'static,
{
    let counters = shared.counters.clone();
    reflector_watch::run_watch_loop(
        api,
        selector,
        kind.metric_label(),
        ready,
        shutdown,
        move |delta| {
            let mut raw = shared.raw.lock().unwrap_or_else(|error| error.into_inner());
            apply(&mut raw, delta);
            shared.republish(&raw);
        },
        move || counters.record_restart(kind),
    )
    .await;
}

// formal: blocked — Publish the same immutable cache using the original object and policy verifiers. | Kubernetes objects and the original typed validators | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::steady_state_select_inventory_and_static_netpol_execute_zero_http_and_zero_lists
pub(super) fn build_projection(config: &AgentSandboxConfig, raw: &RawWatchState) -> PoolProjection {
    let mut projection = PoolProjection {
        pool_names: raw.pools.keys().cloned().collect(),
        template_names: raw.templates.keys().cloned().collect(),
        raw_pools: raw.pools.clone(),
        raw_templates: raw.templates.clone(),
        deleting_templates: raw
            .templates
            .iter()
            .filter(|(_, template)| template.metadata.deletion_timestamp.is_some())
            .map(|(name, template)| (name.clone(), template.uid().unwrap_or_default()))
            .collect(),
        removed_pools: raw.removed_pools.clone(),
        removed_templates: raw.removed_templates.clone(),
        pools_synced: raw.pools_synced,
        templates_synced: raw.templates_synced,
        netpols_synced: raw.netpols_synced,
        ..PoolProjection::default()
    };
    for (name, netpol) in &raw.netpols {
        match static_netpol::extract_cached_static_netpol(config, netpol) {
            Ok(cached) => {
                projection
                    .static_netpols
                    .insert(cached.isolation_profile_sha256.clone(), cached);
            }
            Err(error) => {
                tracing::warn!(
                    network_policy = %name,
                    %error,
                    "ignoring non-conforming NetworkPolicy in reflector cache"
                );
            }
        }
    }
    reflector_watch::observe_cached_pools(
        &raw.pools,
        &raw.templates,
        &config.namespace,
        &config.deployment,
        |pool, template| discovery::verify_cached_pool(config, pool, template),
        |reflector_watch::ObservedPool {
             status,
             pool,
             template,
         }| {
            let op_fence = pool
                .annotations()
                .get(model::POOL_OP_FENCE_ANNOTATION)
                .and_then(|v| v.parse::<u64>().ok());
            let isolation_profile_sha256 = status
                .binding
                .pod_policy
                .template_network_policy
                .as_ref()
                .and_then(|p| static_netpol::isolation_profile_sha256(p).ok());
            let config_sha256 = status.binding.config_sha256.clone();
            let view = CachedPoolView {
                status,
                deleting: pool.metadata.deletion_timestamp.is_some(),
                template_deleting: template
                    .is_some_and(|template| template.metadata.deletion_timestamp.is_some()),
                pool_resource_version: pool.resource_version().unwrap_or_default(),
                template_resource_version: template
                    .and_then(ResourceExt::resource_version)
                    .unwrap_or_default(),
                op_fence,
                isolation_profile_sha256,
            };
            projection.pools.insert(config_sha256, view);
        },
    );
    projection
}
