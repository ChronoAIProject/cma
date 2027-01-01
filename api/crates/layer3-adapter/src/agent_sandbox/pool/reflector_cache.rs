//! 0-LIST deployment-scoped Watch projection for Warm Pool v2 resources.
//!
//! Runs three narrow label-scoped Watch streams (`SandboxWarmPool`, `SandboxTemplate`,
//! `NetworkPolicy`, filtered by `cma/control-plane={deployment}`) and publishes lock-free
//! `Arc<PoolProjection>` snapshots for 0-HTTP hot-path selection, admin inventory reads,
//! and static `NetworkPolicy` verification. Never LISTs or bulk-watches `SandboxClaim`,
//! `Sandbox`, or `Pod`.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cma_sandbox_adapter::management_target_policy::{
    pool_watch_absent, pool_watch_deleting, pool_watch_removed,
};
use k8s_openapi::api::networking::v1::NetworkPolicy;
use kube::api::DynamicObject;
use kube::{Api, Client, ResourceExt};
use tokio::sync::{watch, Notify};
use tokio::task::JoinHandle;

use super::reflector_watch::{
    apply_definition_delta, build_projection, run_watch_loop, WatchDelta,
};
use super::{
    resource, AgentSandboxConfig, NativePoolBinding, NativePoolStatus, API_GROUP, OWNER_LABEL,
    POOL_RESOURCE, TEMPLATE_RESOURCE,
};

/// Pre-validated, read-only projection of one warm pool paired with its template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedPoolView {
    pub status: NativePoolStatus,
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

impl CachedPoolView {
    pub fn is_terminating(&self) -> bool {
        self.deleting || self.template_deleting
    }
}

/// Pre-validated deployment-scoped static `NetworkPolicy` cached for 0-HTTP admission
/// and post-retirement `Op 7 Revive` checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedStaticNetPol {
    pub name: String,
    pub uid: String,
    pub resource_version: String,
    pub isolation_profile_sha256: String,
    pub policy: crate::agent_sandbox::NativeTemplateNetworkPolicy,
    pub deleting: bool,
}

/// Immutable point-in-time snapshot published atomically on every Watch delta.
#[derive(Clone, Debug, Default)]
pub struct PoolProjection {
    /// Verified pools keyed by `config_sha256` (64 lowercase hex).
    pub pools: BTreeMap<String, CachedPoolView>,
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
    pub static_netpols: BTreeMap<String, CachedStaticNetPol>,
    pub pools_synced: bool,
    pub templates_synced: bool,
    pub netpols_synced: bool,
}

impl PoolProjection {
    pub fn is_synced(&self) -> bool {
        self.pools_synced && self.templates_synced && self.netpols_synced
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
pub(super) struct ReflectorCounters {
    pool_restarts: AtomicU64,
    template_restarts: AtomicU64,
    netpol_restarts: AtomicU64,
    last_sync_at_ms: AtomicU64,
}

impl ReflectorCounters {
    pub(super) fn record_restart(&self, kind: WatchKind) {
        let counter = match kind {
            WatchKind::WarmPool => &self.pool_restarts,
            WatchKind::Template => &self.template_restarts,
            WatchKind::NetworkPolicy => &self.netpol_restarts,
        };
        counter.fetch_add(1, Ordering::Relaxed);
        metrics::counter!(WATCH_RESTARTS, "kind" => kind.metric_label()).increment(1);
    }

    fn touch_sync(&self) {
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
pub(super) fn initialize_restart_metrics() {
    for kind in WatchKind::ALL {
        metrics::counter!(WATCH_RESTARTS, "kind" => kind.metric_label()).increment(0);
    }
}

#[derive(Clone, Copy)]
pub(super) enum WatchKind {
    WarmPool,
    Template,
    NetworkPolicy,
}

impl WatchKind {
    const ALL: [Self; 3] = [Self::WarmPool, Self::Template, Self::NetworkPolicy];

    pub(super) fn metric_label(self) -> &'static str {
        match self {
            Self::WarmPool => "sandboxwarmpool",
            Self::Template => "sandboxtemplate",
            Self::NetworkPolicy => "networkpolicy",
        }
    }
}

#[derive(Default)]
pub(super) struct RawWatchState {
    pub(super) pools: BTreeMap<String, DynamicObject>,
    pub(super) templates: BTreeMap<String, DynamicObject>,
    pub(super) netpols: BTreeMap<String, NetworkPolicy>,
    pub(super) removed_pools: BTreeMap<String, String>,
    pub(super) removed_templates: BTreeMap<String, String>,
    pub(super) pools_synced: bool,
    pub(super) templates_synced: bool,
    pub(super) netpols_synced: bool,
}

pub(super) struct SharedState {
    config: AgentSandboxConfig,
    pub(super) raw: Mutex<RawWatchState>,
    tx: watch::Sender<Arc<PoolProjection>>,
    changed: Arc<Notify>,
    pub(super) counters: Arc<ReflectorCounters>,
}

impl SharedState {
    pub(super) fn republish(&self, raw: &RawWatchState) {
        let projection = build_projection(&self.config, raw);
        let _ = self.tx.send(Arc::new(projection));
        self.counters.touch_sync();
        self.changed.notify_waiters();
    }
}

/// Lock-free Watch-backed cache handle shared across hot-path selection, admin reads,
/// and background reconcilers.
#[derive(Clone)]
pub struct PoolReflectorCache {
    projection: watch::Receiver<Arc<PoolProjection>>,
    changed: Arc<Notify>,
    counters: Arc<ReflectorCounters>,
}

/// Owning background handle for the three Watch tasks; aborting on drop prevents task leaks.
pub struct PoolReflectorHandle {
    cache: PoolReflectorCache,
    shutdown: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
}

impl PoolReflectorHandle {
    pub fn cache(&self) -> PoolReflectorCache {
        self.cache.clone()
    }

    pub fn shutdown(mut self) {
        let _ = self.shutdown.send(true);
        for task in self.tasks.drain(..) {
            task.abort();
        }
    }
}

impl Drop for PoolReflectorHandle {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl PoolReflectorCache {
    /// Spawn the three narrow label-scoped Watch tasks. Non-blocking; callers may soft-wait
    /// via `wait_initial_sync` without blocking `/readyz`.
    pub fn spawn(client: Client, config: AgentSandboxConfig) -> PoolReflectorHandle {
        Self::spawn_inner(client, config, None)
    }

    /// Spawn the three narrow label-scoped Watch tasks, waiting until `ready` turns `true`
    /// before issuing the initial `LIST` so preflight-gated clients never hit refused restarts.
    pub fn spawn_when_ready(
        client: Client,
        config: AgentSandboxConfig,
        ready: watch::Receiver<bool>,
    ) -> PoolReflectorHandle {
        Self::spawn_inner(client, config, Some(ready))
    }

    fn spawn_inner(
        client: Client,
        config: AgentSandboxConfig,
        ready: Option<watch::Receiver<bool>>,
    ) -> PoolReflectorHandle {
        let (tx, rx) = watch::channel(Arc::new(PoolProjection::default()));
        let changed = Arc::new(Notify::new());
        let counters = Arc::new(ReflectorCounters::default());
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let shared = Arc::new(SharedState {
            config: config.clone(),
            raw: Mutex::new(RawWatchState::default()),
            tx,
            changed: changed.clone(),
            counters: counters.clone(),
        });
        let selector = format!("{OWNER_LABEL}={}", config.deployment);
        let pools_api = resource(
            client.clone(),
            &config.namespace,
            API_GROUP,
            "v1beta1",
            "SandboxWarmPool",
            POOL_RESOURCE,
        );
        let templates_api = resource(
            client.clone(),
            &config.namespace,
            API_GROUP,
            "v1beta1",
            "SandboxTemplate",
            TEMPLATE_RESOURCE,
        );
        let netpols_api: Api<NetworkPolicy> = Api::namespaced(client, &config.namespace);
        let tasks = vec![
            tokio::spawn(run_watch_loop(
                pools_api,
                selector.clone(),
                WatchKind::WarmPool,
                shared.clone(),
                ready.clone(),
                shutdown_rx.clone(),
                |raw, delta| {
                    apply_definition_delta(
                        &mut raw.pools,
                        &mut raw.removed_pools,
                        &mut raw.pools_synced,
                        delta,
                    );
                },
            )),
            tokio::spawn(run_watch_loop(
                templates_api,
                selector.clone(),
                WatchKind::Template,
                shared.clone(),
                ready.clone(),
                shutdown_rx.clone(),
                |raw, delta| {
                    apply_definition_delta(
                        &mut raw.templates,
                        &mut raw.removed_templates,
                        &mut raw.templates_synced,
                        delta,
                    );
                },
            )),
            tokio::spawn(run_watch_loop(
                netpols_api,
                selector,
                WatchKind::NetworkPolicy,
                shared,
                ready,
                shutdown_rx,
                |raw, delta| match delta {
                    WatchDelta::Reset(items) => {
                        raw.netpols.clear();
                        for obj in items {
                            raw.netpols.insert(obj.name_any(), obj);
                        }
                        raw.netpols_synced = true;
                    }
                    WatchDelta::Upsert(obj) => {
                        raw.netpols.insert(obj.name_any(), obj);
                    }
                    WatchDelta::Delete(name) => {
                        raw.netpols.remove(&name);
                    }
                },
            )),
        ];
        PoolReflectorHandle {
            cache: Self {
                projection: rx,
                changed,
                counters,
            },
            shutdown: shutdown_tx,
            tasks,
        }
    }

    /// Construct a deterministic in-memory cache without a live cluster for unit/contract tests.
    pub fn from_projection(projection: PoolProjection) -> Self {
        let (_tx, rx) = watch::channel(Arc::new(projection));
        Self {
            projection: rx,
            changed: Arc::new(Notify::new()),
            counters: Arc::new(ReflectorCounters::default()),
        }
    }

    /// Soft-wait until all three Watch streams finish initial sync; returns `false` on timeout.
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
    pub fn snapshot(&self) -> Arc<PoolProjection> {
        self.projection.borrow().clone()
    }

    /// O(1) 0-HTTP warm selection by exact `config_sha256` (observed, ready, with a live pool and template).
    pub fn select_cached(&self, config_sha256: &str) -> Option<NativePoolBinding> {
        let snap = self.snapshot();
        snap.pools
            .get(config_sha256)
            .filter(|view| !view.is_terminating() && view.status.has_ready_spare())
            .map(|view| view.status.binding.clone())
    }

    /// O(1) 0-HTTP binding lookup including zero-replica cold pools with live templates.
    pub fn select_cached_any(&self, config_sha256: &str) -> Option<NativePoolBinding> {
        let snap = self.snapshot();
        snap.pools
            .get(config_sha256)
            .filter(|view| !view.is_terminating())
            .map(|view| view.status.binding.clone())
    }

    /// O(1) 0-HTTP lookup of full cached pool view for readiness and fence drift checks.
    pub fn get_pool(&self, config_sha256: &str) -> Option<CachedPoolView> {
        self.snapshot().pools.get(config_sha256).cloned()
    }

    /// O(1) 0-HTTP deployment pool inventory (sorted by pool name, excludes terminating pools and templates).
    pub fn inventory_cached(&self) -> Vec<NativePoolStatus> {
        let snap = self.snapshot();
        let mut items: Vec<NativePoolStatus> = snap
            .pools
            .values()
            .filter(|view| !view.is_terminating())
            .map(|view| view.status.clone())
            .collect();
        items.sort_by(|a, b| a.binding.name.cmp(&b.binding.name));
        items
    }

    /// O(1) 0-HTTP check whether a specific pool name is absent from Watch state.
    // formal: blocked — Read synchronization and pool-name presence from one snapshot. | Reflector snapshot and ordered name index | Require both sync and absence. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_never_trusts_absence_the_watch_did_not_observe
    pub fn is_pool_absent(&self, pool_name: &str) -> bool {
        let snap = self.snapshot();
        pool_watch_absent(snap.pools_synced, snap.pool_names.contains(pool_name))
    }

    // formal: blocked — Read synchronization and template-name presence from one snapshot. | Reflector snapshot and ordered name index | Require both sync and absence. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_never_trusts_absence_the_watch_did_not_observe
    pub fn is_template_absent(&self, template_name: &str) -> bool {
        let snap = self.snapshot();
        pool_watch_absent(
            snap.templates_synced,
            snap.template_names.contains(template_name),
        )
    }

    pub fn synced_pool(&self, pool_name: &str) -> Option<Option<DynamicObject>> {
        let snap = self.snapshot();
        snap.pools_synced
            .then(|| snap.raw_pools.get(pool_name).cloned())
    }

    pub fn synced_template(&self, template_name: &str) -> Option<Option<DynamicObject>> {
        let snap = self.snapshot();
        snap.templates_synced
            .then(|| snap.raw_templates.get(template_name).cloned())
    }

    // formal: blocked — Look up the original deleting template witness. | Reflector snapshot and ordered UID index | Use the retained UID if present. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_uses_the_watch_cache_and_issues_one_get
    pub fn is_template_deleting(&self, template_name: &str, expected_uid: Option<&str>) -> bool {
        let snap = self.snapshot();
        pool_watch_deleting(
            expected_uid,
            snap.deleting_templates.get(template_name).map(String::as_str),
        )
    }

    // formal: blocked — Read pool-name presence and the original removal UID from one snapshot. | Reflector snapshot and ordered name and UID indexes | Require a removed witness for the retained UID and no current name. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_uses_the_watch_cache_and_issues_one_get
    pub fn saw_pool_removed(&self, pool_name: &str, expected_uid: Option<&str>) -> bool {
        let snap = self.snapshot();
        pool_watch_removed(
            snap.pool_names.contains(pool_name),
            expected_uid,
            snap.removed_pools.get(pool_name).map(String::as_str),
        )
    }

    // formal: blocked — Read template-name presence and the original removal UID from one snapshot. | Reflector snapshot and ordered name and UID indexes | Require a removed witness for the retained UID and no current name. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_uses_the_watch_cache_and_issues_one_get
    pub fn saw_template_removed(&self, template_name: &str, expected_uid: Option<&str>) -> bool {
        let snap = self.snapshot();
        pool_watch_removed(
            snap.template_names.contains(template_name),
            expected_uid,
            snap.removed_templates.get(template_name).map(String::as_str),
        )
    }

    pub fn get_static_netpol(&self, isolation_profile_sha256: &str) -> Option<CachedStaticNetPol> {
        self.snapshot()
            .static_netpols
            .get(isolation_profile_sha256)
            .cloned()
    }

    pub fn changed(&self) -> Arc<Notify> {
        self.changed.clone()
    }

    pub fn is_synced(&self) -> bool {
        self.snapshot().is_synced()
    }

    pub fn health(&self) -> ReflectorHealth {
        ReflectorHealth {
            initial_sync_complete: self.is_synced(),
            pool_watch_restarts: self.counters.pool_restarts.load(Ordering::Relaxed),
            template_watch_restarts: self.counters.template_restarts.load(Ordering::Relaxed),
            netpol_watch_restarts: self.counters.netpol_restarts.load(Ordering::Relaxed),
            last_sync_at_ms: self.counters.last_sync_at_ms.load(Ordering::Relaxed),
        }
    }
}
