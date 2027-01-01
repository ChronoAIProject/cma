//! Immutable native reflector snapshot and observed-resource cache.

use kube::api::DynamicObject;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{watch, Notify};

use super::reflector_cache_policy::{
    reflector_cache_absence, reflector_cache_deleting_uid, reflector_cache_live,
    reflector_cache_removed_uid, reflector_cache_synced, reflector_restart_destination,
    reflector_synced_lookup,
};

pub use super::reflector_cache_policy::WatchKind;

/// Pre-validated, read-only projection of one warm pool paired with its template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedPoolView<S> {
    pub status: S,
    /// The pool itself carries a deletion timestamp.
    pub deleting: bool,
    /// The verified template carries a deletion timestamp.
    pub template_deleting: bool,
    pub pool_resource_version: String,
    pub template_resource_version: String,
    /// Monotonic control-plane fence watermark (`cma/pool-op-fence`) if present.
    pub op_fence: Option<u64>,
    /// Static network isolation profile digest (`cma/isolation-profile-sha256`) if configured.
    pub isolation_profile_sha256: Option<String>,
}

impl<S> CachedPoolView<S> {
    // formal: core — Use both observed deletion flags for the same pool and template. | agent_sandbox::pool::reflector_cache_policy::reflector_cache_live
    pub fn is_terminating(&self) -> bool {
        !reflector_cache_live(self.deleting, self.template_deleting)
    }
}

/// Pre-validated deployment-scoped static `NetworkPolicy` cached for 0-HTTP admission
/// and post-retirement `Op 7 Revive` checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedStaticNetPol<P> {
    pub name: String,
    pub uid: String,
    pub resource_version: String,
    pub isolation_profile_sha256: String,
    pub policy: P,
    pub deleting: bool,
}

/// Immutable point-in-time snapshot published atomically on every Watch delta.
#[derive(Clone, Debug)]
pub struct PoolProjection<S, P> {
    /// Verified pools keyed by `config_sha256` (64 lowercase hex).
    pub pools: BTreeMap<String, CachedPoolView<S>>,
    /// Raw pool resource names observed in Watch state (including deleting/invalid objects).
    pub pool_names: BTreeSet<String>,
    /// Raw template resource names observed in Watch state (including deleting/invalid objects).
    pub template_names: BTreeSet<String>,
    /// Raw pool objects observed in Watch state keyed by resource name.
    pub raw_pools: BTreeMap<String, DynamicObject>,
    /// Raw template objects observed in Watch state keyed by resource name.
    pub raw_templates: BTreeMap<String, DynamicObject>,
    /// Templates whose Watch object carries a `deletionTimestamp`, with their UIDs.
    pub deleting_templates: BTreeMap<String, String>,
    /// Pools this Watch saw and then saw removed, with the removed object's UID.
    pub removed_pools: BTreeMap<String, String>,
    /// Templates this Watch saw and then saw removed, with the removed object's UID.
    pub removed_templates: BTreeMap<String, String>,
    /// Verified static `NetworkPolicy` objects keyed by `isolation_profile_sha256` (64 hex).
    pub static_netpols: BTreeMap<String, CachedStaticNetPol<P>>,
    pub pools_synced: bool,
    pub templates_synced: bool,
    pub netpols_synced: bool,
}

impl<S, P> PoolProjection<S, P> {
    // formal: core — Match the three original Watch synchronization flags. | agent_sandbox::pool::reflector_cache_policy::reflector_cache_synced
    pub fn is_synced(&self) -> bool {
        reflector_cache_synced(
            self.pools_synced,
            self.templates_synced,
            self.netpols_synced,
        )
    }
}

/// Point-in-time reflector diagnostics for metrics and contract verification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReflectorHealth {
    pub initial_sync_complete: bool,
    pub pool_watch_restarts: u64,
    pub template_watch_restarts: u64,
    pub netpol_watch_restarts: u64,
    pub last_sync_at_ms: u64,
}

#[derive(Default)]
pub struct ReflectorCounters {
    restarts: [AtomicU64; 3],
    last_sync_at_ms: AtomicU64,
}

impl ReflectorCounters {
    // formal: blocked — Record the matching watch-kind restart counter and metric. | Atomics and metrics | Increment exactly one observed kind. | reflector_cache::reflector_sync_and_restart_routes_are_exact
    pub fn record_restart(&self, kind: WatchKind) {
        let (index, label) = reflector_restart_destination(kind);
        self.restarts[index].fetch_add(1, Ordering::Relaxed);
        metrics::counter!(WATCH_RESTARTS, "kind" => label).increment(1);
    }

    // formal: blocked — Record the wall-clock millisecond of the latest publication. | Rust SystemTime and atomics | Keep zero fallback and relaxed ordering. | reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
    pub fn touch_sync(&self) {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.last_sync_at_ms.store(now_ms, Ordering::Relaxed);
    }
}

const WATCH_RESTARTS: &str = "cma_warm_pool_watch_restarts_total";

/// Register every kind's restart series at zero. The initial listing and
/// first synchronization are not restarts; only a failed watch counts.
// formal: blocked — Register the three exact metric labels at zero. | Metrics | Preserve the initial series without recording any attempt as a restart. | reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
pub fn initialize_restart_metrics() {
    for kind in WatchKind::ALL {
        metrics::counter!(WATCH_RESTARTS, "kind" => kind.metric_label()).increment(0);
    }
}

impl WatchKind {
    const ALL: [Self; 3] = [Self::WarmPool, Self::Template, Self::NetworkPolicy];

    // formal: core — Use the same proved descriptor for metric and atomic destination. | agent_sandbox::pool::reflector_cache_policy::reflector_restart_destination
    pub fn metric_label(self) -> &'static str {
        reflector_restart_destination(self).1
    }
}

impl<S, P> Default for PoolProjection<S, P> {
    // formal: no decision — Construct an empty immutable snapshot before any Watch synchronizes.
    fn default() -> Self {
        Self {
            pools: BTreeMap::new(),
            pool_names: BTreeSet::new(),
            template_names: BTreeSet::new(),
            raw_pools: BTreeMap::new(),
            raw_templates: BTreeMap::new(),
            deleting_templates: BTreeMap::new(),
            removed_pools: BTreeMap::new(),
            removed_templates: BTreeMap::new(),
            static_netpols: BTreeMap::new(),
            pools_synced: false,
            templates_synced: false,
            netpols_synced: false,
        }
    }
}

#[derive(Clone)]
pub struct PoolReflectorCache<S, P> {
    projection: watch::Receiver<Arc<PoolProjection<S, P>>>,
    changed: Arc<Notify>,
    counters: Arc<ReflectorCounters>,
}

impl<S: Clone, P: Clone> PoolReflectorCache<S, P> {
    // formal: no decision — Retain the original published snapshot channel and its counters.
    pub fn new(
        projection: watch::Receiver<Arc<PoolProjection<S, P>>>,
        changed: Arc<Notify>,
        counters: Arc<ReflectorCounters>,
    ) -> Self {
        Self {
            projection,
            changed,
            counters,
        }
    }
    /// Construct a deterministic in-memory cache without a live cluster for unit/contract tests.
    // formal: no decision — Open the deterministic cache over the original supplied snapshot.
    pub fn from_projection(projection: PoolProjection<S, P>) -> Self {
        let (_tx, rx) = watch::channel(Arc::new(projection));
        Self {
            projection: rx,
            changed: Arc::new(Notify::new()),
            counters: Arc::new(ReflectorCounters::default()),
        }
    }

    /// Soft-wait until all three Watch streams finish initial sync; returns `false` on timeout.
    // formal: blocked — Wait for the original complete snapshot inside the caller budget. | Tokio Watch and time | Keep closed channel and timeout as false. | reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
    pub async fn wait_initial_sync(&self, budget: Duration) -> bool {
        let mut rx = self.projection.clone();
        tokio::time::timeout(budget, async move {
            loop {
                if rx.borrow().is_synced() {
                    return true;
                }
                if rx.changed().await.is_err() {
                    return false;
                }
            }
        })
        .await
        .unwrap_or(false)
    }

    /// O(1) lock-free snapshot read (0 K8s HTTP calls).
    // formal: no decision — Borrow and clone the current immutable Watch snapshot.
    pub fn snapshot(&self) -> Arc<PoolProjection<S, P>> {
        self.projection.borrow().clone()
    }

    // formal: blocked — Select an exact live config digest and apply the original readiness validator. | BTreeMap and typed cached pool | Match the requested digest and live pool and template before exposing the original status. | reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
    pub fn select<T>(&self, config_sha256: &str, select_status: impl FnOnce(&S) -> Option<T>) -> Option<T> {
        let snapshot = self.snapshot();
        let view = snapshot
            .pools
            .get(config_sha256)
            .filter(|view| !view.is_terminating())?;
        select_status(&view.status)
    }

    /// O(1) 0-HTTP lookup of full cached pool view for readiness and fence drift checks.
    // formal: blocked — Get the entry at the exact retained digest. | BTreeMap lookup | Clone the exact cached view. | reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
    pub fn get_pool(&self, config_sha256: &str) -> Option<CachedPoolView<S>> {
        self.snapshot().pools.get(config_sha256).cloned()
    }

    /// O(1) 0-HTTP deployment pool inventory (sorted by pool name, excludes terminating pools and templates).
    // formal: blocked — Sort the live cached entries using the original ordering. | BTreeMap and Rust sorting | Exclude either terminating definition before applying the existing order. | reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
    pub fn inventory_cached(&self, compare: impl FnMut(&S, &S) -> std::cmp::Ordering) -> Vec<S> {
        let snap = self.snapshot();
        let mut items: Vec<S> = snap
            .pools
            .values()
            .filter(|view| !view.is_terminating())
            .map(|view| view.status.clone())
            .collect();
        items.sort_by(compare);
        items
    }

    /// O(1) 0-HTTP check whether a specific pool name is absent from Watch state.
    // formal: core — Forward actual synchronized pool presence. | agent_sandbox::pool::reflector_cache_policy::reflector_cache_absence
    pub fn is_pool_absent(&self, pool_name: &str) -> bool {
        let snap = self.snapshot();
        reflector_cache_absence(snap.pools_synced, snap.pool_names.contains(pool_name))
    }

    // formal: core — Forward actual synchronized template presence. | agent_sandbox::pool::reflector_cache_policy::reflector_cache_absence
    pub fn is_template_absent(&self, template_name: &str) -> bool {
        let snap = self.snapshot();
        reflector_cache_absence(
            snap.templates_synced,
            snap.template_names.contains(template_name),
        )
    }

    // formal: blocked — Report a raw pool only after initial synchronization. | Watch snapshot and BTreeMap lookup | Keep absent distinct from unsynchronized. | reflector_cache::reflector_sync_and_restart_routes_are_exact
    pub fn synced_pool(&self, pool_name: &str) -> Option<Option<DynamicObject>> {
        let snap = self.snapshot();
        reflector_synced_lookup(snap.pools_synced, snap.raw_pools.get(pool_name))
            .map(|entry| entry.cloned())
    }

    // formal: blocked — Report a raw template only after initial synchronization. | Watch snapshot and BTreeMap lookup | Keep absent distinct from unsynchronized. | reflector_cache::reflector_sync_and_restart_routes_are_exact
    pub fn synced_template(&self, template_name: &str) -> Option<Option<DynamicObject>> {
        let snap = self.snapshot();
        reflector_synced_lookup(snap.templates_synced, snap.raw_templates.get(template_name))
            .map(|entry| entry.cloned())
    }

    // formal: core — Compare the exact observed deletion UID with the optional retained UID. | agent_sandbox::pool::reflector_cache_policy::reflector_cache_deleting_uid
    pub fn is_template_deleting(&self, template_name: &str, expected_uid: Option<&str>) -> bool {
        reflector_cache_deleting_uid(
            self.snapshot()
                .deleting_templates
                .get(template_name)
                .map(String::as_str),
            expected_uid,
        )
    }

    // formal: core — Use actual current name presence and the exact witnessed pool UID. | agent_sandbox::pool::reflector_cache_policy::reflector_cache_removed_uid
    pub fn saw_pool_removed(&self, pool_name: &str, expected_uid: Option<&str>) -> bool {
        let snapshot = self.snapshot();
        reflector_cache_removed_uid(
            snapshot.pool_names.contains(pool_name),
            snapshot.removed_pools.get(pool_name).map(String::as_str),
            expected_uid,
        )
    }

    // formal: core — Use actual current name presence and the exact witnessed template UID. | agent_sandbox::pool::reflector_cache_policy::reflector_cache_removed_uid
    pub fn saw_template_removed(&self, template_name: &str, expected_uid: Option<&str>) -> bool {
        let snapshot = self.snapshot();
        reflector_cache_removed_uid(
            snapshot.template_names.contains(template_name),
            snapshot
                .removed_templates
                .get(template_name)
                .map(String::as_str),
            expected_uid,
        )
    }

    // formal: blocked — Return only the exact digest entry from the existing static policy map. | BTreeMap lookup | Preserve the original cached policy and identity. | reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
    pub fn get_static_netpol(
        &self,
        isolation_profile_sha256: &str,
    ) -> Option<CachedStaticNetPol<P>> {
        self.snapshot()
            .static_netpols
            .get(isolation_profile_sha256)
            .cloned()
    }

    // formal: no decision — Clone the original publication notification handle.
    pub fn changed(&self) -> Arc<Notify> {
        self.changed.clone()
    }

    // formal: core — Check synchronization using all three actual Watch flags. | agent_sandbox::pool::reflector_cache_policy::reflector_cache_synced
    pub fn is_synced(&self) -> bool {
        self.snapshot().is_synced()
    }

    // formal: blocked — Record the exact current synchronization state and counters. | Atomics | Preserve each observed watch count and the original timestamp. | reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
    pub fn health(&self) -> ReflectorHealth {
        ReflectorHealth {
            initial_sync_complete: self.is_synced(),
            pool_watch_restarts: self.counters.restarts
                [reflector_restart_destination(WatchKind::WarmPool).0]
                .load(Ordering::Relaxed),
            template_watch_restarts: self.counters.restarts
                [reflector_restart_destination(WatchKind::Template).0]
                .load(Ordering::Relaxed),
            netpol_watch_restarts: self.counters.restarts
                [reflector_restart_destination(WatchKind::NetworkPolicy).0]
                .load(Ordering::Relaxed),
            last_sync_at_ms: self.counters.last_sync_at_ms.load(Ordering::Relaxed),
        }
    }
}
