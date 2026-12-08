//! Generic label-scoped Kubernetes List+Watch driver with BOOKMARK, 410 Gone, and backoff recovery.
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use kube::api::{DynamicObject, ListParams, WatchEvent, WatchParams};
use kube::{Api, ResourceExt};
use serde::de::DeserializeOwned;
use tokio::sync::watch;

use super::reflector_cache::{
    CachedPoolView, PoolProjection, RawWatchState, SharedState, WatchKind,
};
use super::{discovery, model, static_netpol, AgentSandboxConfig, OWNER_LABEL};

const WATCH_TIMEOUT_SECS: u32 = 290;
const INITIAL_BACKOFF_MS: u64 = 250;
const MAX_BACKOFF_MS: u64 = 10_000;
/// Removals remembered per kind. Forgetting one costs its retirement only a confirming GET.
const REMEMBERED_REMOVALS: usize = 256;

pub(super) enum WatchDelta<K> {
    Reset(Vec<K>),
    Upsert(K),
    Delete(String),
}

/// Apply a pool or template delta, remembering the UID of every object this Watch saw and
/// then saw removed. Absence alone proves nothing, because a lagging Watch may not yet have
/// delivered an object created moments ago.
pub(super) fn apply_definition_delta(
    objects: &mut BTreeMap<String, DynamicObject>,
    removed: &mut BTreeMap<String, String>,
    synced: &mut bool,
    delta: WatchDelta<DynamicObject>,
) {
    match delta {
        WatchDelta::Reset(items) => {
            let previous = std::mem::take(objects);
            for obj in items {
                let name = obj.name_any();
                removed.remove(&name);
                objects.insert(name, obj);
            }
            // A fresh LIST is authoritative: an object it no longer returns was removed.
            for (name, obj) in previous {
                if !objects.contains_key(&name) {
                    remember_removal(removed, name, &obj);
                }
            }
            *synced = true;
        }
        WatchDelta::Upsert(obj) => {
            let name = obj.name_any();
            removed.remove(&name);
            objects.insert(name, obj);
        }
        WatchDelta::Delete(name) => {
            if let Some(obj) = objects.remove(&name) {
                remember_removal(removed, name, &obj);
            }
        }
    }
}

fn remember_removal(removed: &mut BTreeMap<String, String>, name: String, obj: &DynamicObject) {
    if removed.len() >= REMEMBERED_REMOVALS && !removed.contains_key(&name) {
        removed.pop_first();
    }
    removed.insert(name, obj.uid().unwrap_or_default());
}

pub(super) async fn run_watch_loop<K, F>(
    api: Api<K>,
    selector: String,
    kind: WatchKind,
    shared: Arc<SharedState>,
    ready: Option<watch::Receiver<bool>>,
    mut shutdown: watch::Receiver<bool>,
    apply: F,
) where
    K: Clone + DeserializeOwned + Debug + ResourceExt + Send + 'static,
    F: Fn(&mut RawWatchState, WatchDelta<K>) + Send + 'static,
{
    if let Some(mut ready) = ready {
        while !*ready.borrow() {
            tokio::select! {
                biased;
                _ = shutdown.changed() => return,
                changed = ready.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
            }
        }
    }
    let mut last_rv = String::new();
    let mut backoff_ms = INITIAL_BACKOFF_MS;
    loop {
        if *shutdown.borrow() {
            return;
        }
        if last_rv.is_empty() {
            match api.list(&ListParams::default().labels(&selector)).await {
                Ok(list) => {
                    last_rv = list.metadata.resource_version.unwrap_or_default();
                    let mut raw = shared.raw.lock().unwrap_or_else(|e| e.into_inner());
                    apply(&mut raw, WatchDelta::Reset(list.items));
                    shared.republish(&raw);
                    backoff_ms = INITIAL_BACKOFF_MS;
                }
                Err(error) => {
                    tracing::warn!(
                        kind = kind.metric_label(),
                        %error,
                        "warm pool reflector initial list failed"
                    );
                    shared.counters.record_restart(kind);
                    if sleep_or_shutdown(&mut shutdown, backoff_ms).await {
                        return;
                    }
                    backoff_ms = (backoff_ms * 2).min(MAX_BACKOFF_MS);
                    continue;
                }
            }
        }
        let wp = WatchParams::default()
            .labels(&selector)
            .timeout(WATCH_TIMEOUT_SECS);
        let stream = match api.watch(&wp, &last_rv).await {
            Ok(stream) => {
                backoff_ms = INITIAL_BACKOFF_MS;
                stream
            }
            Err(kube::Error::Api(status)) if status.code == 410 => {
                tracing::debug!(
                    kind = kind.metric_label(),
                    "warm pool watch resourceVersion expired (410); resyncing"
                );
                shared.counters.record_restart(kind);
                last_rv.clear();
                continue;
            }
            Err(error) => {
                tracing::warn!(
                    kind = kind.metric_label(),
                    %error,
                    "warm pool watch stream connect failed"
                );
                shared.counters.record_restart(kind);
                if sleep_or_shutdown(&mut shutdown, backoff_ms).await {
                    return;
                }
                backoff_ms = (backoff_ms * 2).min(MAX_BACKOFF_MS);
                continue;
            }
        };
        tokio::pin!(stream);
        loop {
            let next = tokio::select! {
                biased;
                _ = shutdown.changed() => return,
                item = stream.next() => item,
            };
            match next {
                Some(Ok(WatchEvent::Added(obj) | WatchEvent::Modified(obj))) => {
                    if let Some(rv) = obj.resource_version().filter(|v| !v.is_empty()) {
                        last_rv = rv;
                    }
                    let mut raw = shared.raw.lock().unwrap_or_else(|e| e.into_inner());
                    apply(&mut raw, WatchDelta::Upsert(obj));
                    shared.republish(&raw);
                }
                Some(Ok(WatchEvent::Deleted(obj))) => {
                    if let Some(rv) = obj.resource_version().filter(|v| !v.is_empty()) {
                        last_rv = rv;
                    }
                    let mut raw = shared.raw.lock().unwrap_or_else(|e| e.into_inner());
                    apply(&mut raw, WatchDelta::Delete(obj.name_any()));
                    shared.republish(&raw);
                }
                Some(Ok(WatchEvent::Bookmark(bm))) => {
                    if !bm.metadata.resource_version.is_empty() {
                        last_rv = bm.metadata.resource_version;
                    }
                }
                Some(Ok(WatchEvent::Error(status))) => {
                    tracing::warn!(
                        kind = kind.metric_label(),
                        code = status.code,
                        reason = %status.reason,
                        "warm pool watch stream returned error status"
                    );
                    shared.counters.record_restart(kind);
                    if status.code == 410 {
                        last_rv.clear();
                    }
                    break;
                }
                Some(Err(error)) => {
                    tracing::warn!(
                        kind = kind.metric_label(),
                        %error,
                        "warm pool watch stream error"
                    );
                    shared.counters.record_restart(kind);
                    if sleep_or_shutdown(&mut shutdown, backoff_ms).await {
                        return;
                    }
                    backoff_ms = (backoff_ms * 2).min(MAX_BACKOFF_MS);
                    break;
                }
                None => break,
            }
        }
    }
}

async fn sleep_or_shutdown(shutdown: &mut watch::Receiver<bool>, backoff_ms: u64) -> bool {
    tokio::select! {
        biased;
        _ = shutdown.changed() => true,
        _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => *shutdown.borrow(),
    }
}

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
    for (name, pool) in &raw.pools {
        if pool.namespace().as_deref() != Some(&config.namespace)
            || pool.labels().get(OWNER_LABEL) != Some(&config.deployment)
        {
            continue;
        }
        let template_name = pool
            .data
            .pointer("/spec/sandboxTemplateRef/name")
            .and_then(serde_json::Value::as_str);
        let template = template_name.and_then(|t| raw.templates.get(t));
        match discovery::verify_cached_pool(config, pool, template) {
            Ok(status) => {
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
            }
            Err(error) => {
                tracing::warn!(
                    pool = %name,
                    %error,
                    "isolating unhealthy warm pool in reflector cache"
                );
            }
        }
    }
    projection
}
