//! Generic label-scoped Kubernetes List+Watch driver with BOOKMARK, 410 Gone, and backoff recovery.
use std::collections::BTreeMap;
use std::fmt::{Debug, Display};
use std::time::Duration;

use futures_util::StreamExt;
use kube::api::{DynamicObject, ListParams, WatchEvent, WatchParams};
use kube::{Api, ResourceExt};
use serde::de::DeserializeOwned;
use tokio::sync::watch;

use super::discovery_policy::discovery_inventory_optional;
use super::reflector_watch_policy::{
    reflector_accept_watch_version, reflector_backoff, reflector_pool_scope, reflector_removal,
    reflector_remove_evict, reflector_resource_version_expired, RemovalWitness,
};

const WATCH_TIMEOUT_SECS: u32 = 290;
const INITIAL_BACKOFF_MS: u64 = 250;

pub enum WatchDelta<K> {
    Reset(Vec<K>),
    Upsert(K),
    Delete(String),
}

/// Apply a pool or template delta, remembering the UID of every object this Watch saw and
/// then saw removed. Absence alone proves nothing, because a lagging Watch may not yet have
/// delivered an object created moments ago.
// formal: blocked — Retain exact witnessed removals across complete Watch deltas. | Kubernetes DynamicObject and BTreeMap | Use the actual prior object after deletion and remove the witness after reappearance. | reflector_watch::reflector_keeps_only_exact_witnessed_removals
pub fn apply_definition_delta(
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
                apply_removal_witness(removed, name.clone(), true, None);
                objects.insert(name, obj);
            }
            // A fresh LIST is authoritative: an object it no longer returns was removed.
            for (name, obj) in previous {
                let present = objects.contains_key(&name);
                apply_removal_witness(removed, name, present, Some(obj.uid()));
            }
            *synced = true;
        }
        WatchDelta::Upsert(obj) => {
            let name = obj.name_any();
            apply_removal_witness(removed, name.clone(), true, None);
            objects.insert(name, obj);
        }
        WatchDelta::Delete(name) => {
            let previous_uid = objects.remove(&name).map(|object| object.uid());
            apply_removal_witness(removed, name, false, previous_uid);
        }
    }
}

// formal: blocked — Keep the original observed UID in the bounded ordered removal set. | BTreeMap and Kubernetes UID | Evict the first key only for a new name at the full capacity. | reflector_watch::reflector_keeps_only_exact_witnessed_removals
fn apply_removal_witness(
    removed: &mut BTreeMap<String, String>,
    name: String,
    present: bool,
    previous_uid: Option<Option<String>>,
) {
    match reflector_removal(present, previous_uid) {
        RemovalWitness::Clear => {
            removed.remove(&name);
        }
        RemovalWitness::Keep => {}
        RemovalWitness::Record(uid) => remember_removal(removed, name, uid),
        RemovalWitness::RecordMissingUid => remember_removal(removed, name, String::new()),
    }
}

// formal: blocked — Keep the bounded ordered witnessed-removal map. | BTreeMap | Apply the original eviction rule to the current key and size. | reflector_watch::reflector_keeps_only_exact_witnessed_removals
fn remember_removal(removed: &mut BTreeMap<String, String>, name: String, uid: String) {
    if reflector_remove_evict(removed.len(), removed.contains_key(&name)) {
        removed.pop_first();
    }
    removed.insert(name, uid);
}

// formal: blocked — Preserve the selected resource’s List and Watch lifecycle. | Kubernetes Watch streams, Tokio timers and original publication callbacks | Apply each exact delta, retain the bookmark and 410 behavior, and cancel through the original shutdown watch. | reflector_watch::reflector_restart_rules_keep_exact_boundaries
pub async fn run_watch_loop<K, F, R>(
    api: Api<K>,
    selector: String,
    kind: &'static str,
    ready: Option<watch::Receiver<bool>>,
    mut shutdown: watch::Receiver<bool>,
    apply: F,
    restart: R,
) where
    K: Clone + DeserializeOwned + Debug + ResourceExt + Send + 'static,
    F: Fn(WatchDelta<K>) + Send + 'static,
    R: Fn() + Send + 'static,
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
                    apply(WatchDelta::Reset(list.items));
                    backoff_ms = INITIAL_BACKOFF_MS;
                }
                Err(error) => {
                    tracing::warn!(
                        kind,
                        %error,
                        "warm pool reflector initial list failed"
                    );
                    restart();
                    if sleep_or_shutdown(&mut shutdown, backoff_ms).await {
                        return;
                    }
                    backoff_ms = reflector_backoff(backoff_ms);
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
            Err(kube::Error::Api(status)) if reflector_resource_version_expired(status.code) => {
                tracing::debug!(
                    kind,
                    "warm pool watch resourceVersion expired (410); resyncing"
                );
                restart();
                last_rv.clear();
                continue;
            }
            Err(error) => {
                tracing::warn!(
                    kind,
                    %error,
                    "warm pool watch stream connect failed"
                );
                restart();
                if sleep_or_shutdown(&mut shutdown, backoff_ms).await {
                    return;
                }
                backoff_ms = reflector_backoff(backoff_ms);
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
                    if let Some(rv) =
                        reflector_accept_watch_version(obj.meta().resource_version.as_deref())
                    {
                        last_rv = rv.to_owned();
                    }
                    apply(WatchDelta::Upsert(obj));
                }
                Some(Ok(WatchEvent::Deleted(obj))) => {
                    if let Some(rv) =
                        reflector_accept_watch_version(obj.meta().resource_version.as_deref())
                    {
                        last_rv = rv.to_owned();
                    }
                    apply(WatchDelta::Delete(obj.name_any()));
                }
                Some(Ok(WatchEvent::Bookmark(bm))) => {
                    if let Some(rv) =
                        reflector_accept_watch_version(Some(&bm.metadata.resource_version))
                    {
                        last_rv = rv.to_owned();
                    }
                }
                Some(Ok(WatchEvent::Error(status))) => {
                    tracing::warn!(
                        kind,
                        code = status.code,
                        reason = %status.reason,
                        "warm pool watch stream returned error status"
                    );
                    restart();
                    if reflector_resource_version_expired(status.code) {
                        last_rv.clear();
                    }
                    break;
                }
                Some(Err(error)) => {
                    tracing::warn!(
                        kind,
                        %error,
                        "warm pool watch stream error"
                    );
                    restart();
                    if sleep_or_shutdown(&mut shutdown, backoff_ms).await {
                        return;
                    }
                    backoff_ms = reflector_backoff(backoff_ms);
                    break;
                }
                None => break,
            }
        }
    }
}

// formal: blocked — Wait the same retry delay or return on shutdown. | Tokio time and watch channel | Preserve shutdown priority and the existing wake condition. | reflector_watch::reflector_restart_rules_keep_exact_boundaries
async fn sleep_or_shutdown(shutdown: &mut watch::Receiver<bool>, backoff_ms: u64) -> bool {
    tokio::select! {
        biased;
        _ = shutdown.changed() => true,
        _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => *shutdown.borrow(),
    }
}

/// Unmodified provider metadata needed by the already-verified cache entry.
pub struct ObservedPool<'a, T> {
    pub status: T,
    pub pool: &'a DynamicObject,
    pub template: Option<&'a DynamicObject>,
}

// formal: blocked — Qualify and project only the exact watched pool and its original referenced template. | Kubernetes resource metadata and original definition verifier | Match the actual namespace and deployment before resolving the exact raw template reference and use the original verification outcome. | reflector_watch::reflector_pool_scope_keeps_the_original_template
pub fn observe_cached_pools<T, E: Display>(
    pools: &BTreeMap<String, DynamicObject>,
    templates: &BTreeMap<String, DynamicObject>,
    namespace: &str,
    deployment: &str,
    mut verify: impl FnMut(&DynamicObject, Option<&DynamicObject>) -> Result<T, E>,
    mut store: impl FnMut(ObservedPool<'_, T>),
) {
    for (name, pool) in pools {
        if !reflector_pool_scope(
            namespace,
            deployment,
            pool.metadata.namespace.as_deref(),
            pool.labels().get(super::OWNER_LABEL).map(String::as_str),
        ) {
            continue;
        }
        let template_name = pool
            .data
            .pointer("/spec/sandboxTemplateRef/name")
            .and_then(serde_json::Value::as_str);
        let template = template_name.and_then(|name| templates.get(name));
        let verified = verify(pool, template);
        if let Err(error) = &verified {
            tracing::warn!(pool = %name, %error, "isolating unhealthy warm pool in reflector cache");
        }
        if let Some(status) = discovery_inventory_optional(verified) {
            store(ObservedPool {
                status,
                pool,
                template,
            });
        }
    }
}
