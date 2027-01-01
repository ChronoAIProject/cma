//! 0-LIST deployment-scoped Watch projection for Warm Pool v2 resources.
//!
//! Runs three narrow label-scoped Watch streams (`SandboxWarmPool`, `SandboxTemplate`,
//! `NetworkPolicy`, filtered by `cma/control-plane={deployment}`) and publishes lock-free
//! `Arc<PoolProjection>` snapshots for 0-HTTP hot-path selection, admin inventory reads,
//! and static `NetworkPolicy` verification. Never LISTs or bulk-watches `SandboxClaim`,
//! `Sandbox`, or `Pod`.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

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

use cma_sandbox_adapter::reflector_cache;
pub use reflector_cache::ReflectorHealth;
pub(super) use reflector_cache::{initialize_restart_metrics, ReflectorCounters, WatchKind};

pub type CachedPoolView = reflector_cache::CachedPoolView<NativePoolStatus>;
pub type CachedStaticNetPol =
    reflector_cache::CachedStaticNetPol<crate::agent_sandbox::NativeTemplateNetworkPolicy>;
pub type PoolProjection = reflector_cache::PoolProjection<
    NativePoolStatus,
    crate::agent_sandbox::NativeTemplateNetworkPolicy,
>;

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
    // formal: blocked — Publish one immutable snapshot and wake the existing readers. | Tokio Watch and Notify | Keep the original lock, timestamp and wake order. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
    pub(super) fn republish(&self, raw: &RawWatchState) {
        let projection = build_projection(&self.config, raw);
        let _ = self.tx.send(Arc::new(projection));
        self.counters.touch_sync();
        self.changed.notify_waiters();
    }
}

/// Lock-free provider cache with the original Layer 3 status and NetworkPolicy types.
#[derive(Clone)]
pub struct PoolReflectorCache(
    reflector_cache::PoolReflectorCache<
        NativePoolStatus,
        crate::agent_sandbox::NativeTemplateNetworkPolicy,
    >,
);

/// Owning background handle for the three Watch tasks; aborting on drop prevents task leaks.
pub struct PoolReflectorHandle {
    cache: PoolReflectorCache,
    shutdown: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
}

impl PoolReflectorHandle {
    // formal: no decision — Clone the same shared cache handle.
    pub fn cache(&self) -> PoolReflectorCache {
        self.cache.clone()
    }

    // formal: blocked — Signal and cancel the exact owned Watch tasks. | Tokio Watch and JoinHandle | Abort the three original background handles. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
    pub fn shutdown(mut self) {
        let _ = self.shutdown.send(true);
        for task in self.tasks.drain(..) {
            task.abort();
        }
    }
}

impl Drop for PoolReflectorHandle {
    // formal: blocked — Cancel the exact owned Watch tasks when the handle drops. | Tokio Watch and JoinHandle | Send the bound shutdown and abort the same tasks. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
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
    // formal: blocked — Start the same configured reflector without a readiness gate. | Tokio Watch tasks | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
    pub fn spawn(client: Client, config: AgentSandboxConfig) -> PoolReflectorHandle {
        Self::spawn_inner(client, config, None)
    }

    /// Spawn the three narrow label-scoped Watch tasks, waiting until `ready` turns `true`
    /// before issuing the initial `LIST` so preflight-gated clients never hit refused restarts.
    // formal: blocked — Start the existing configured reflector after its readiness receiver. | Tokio readiness receiver and Watch tasks | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
    pub fn spawn_when_ready(
        client: Client,
        config: AgentSandboxConfig,
        ready: watch::Receiver<bool>,
    ) -> PoolReflectorHandle {
        Self::spawn_inner(client, config, Some(ready))
    }

    // formal: blocked — Open the exact three configured provider Watch resources and publish their original independent state. | Kubernetes Api and Tokio | Keep the owner selector and the exact paired definition and network policy tasks. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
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
            cache: Self(reflector_cache::PoolReflectorCache::new(
                rx, changed, counters,
            )),
            shutdown: shutdown_tx,
            tasks,
        }
    }

    // formal: no decision — Wrap the unchanged deterministic cache that uses the caller’s snapshot.
    pub fn from_projection(projection: PoolProjection) -> Self {
        Self(reflector_cache::PoolReflectorCache::from_projection(
            projection,
        ))
    }

    // formal: blocked — Keep the original synchronized snapshot wait. | Tokio Watch snapshot and deadline | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
    pub async fn wait_initial_sync(&self, budget: std::time::Duration) -> bool {
        self.0.wait_initial_sync(budget).await
    }

    // formal: no decision — Return the exact immutable snapshot.
    pub fn snapshot(&self) -> Arc<PoolProjection> {
        self.0.snapshot()
    }

    // formal: blocked — Return the cached view at the original digest. | Kubernetes Watch snapshot and ordered lookup | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::steady_state_select_inventory_and_static_netpol_execute_zero_http_and_zero_lists
    pub fn get_pool(&self, config_sha256: &str) -> Option<CachedPoolView> {
        self.0.get_pool(config_sha256)
    }

    // formal: blocked — Qualify absence on the same watched pool name. | Kubernetes Watch snapshot and ordered name lookup | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_never_trusts_absence_the_watch_did_not_observe
    pub fn is_pool_absent(&self, pool_name: &str) -> bool {
        self.0.is_pool_absent(pool_name)
    }

    // formal: blocked — Qualify absence on the same watched template name. | Kubernetes Watch snapshot and ordered name lookup | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_never_trusts_absence_the_watch_did_not_observe
    pub fn is_template_absent(&self, template_name: &str) -> bool {
        self.0.is_template_absent(template_name)
    }

    // formal: blocked — Return the original synchronized pool lookup. | Kubernetes Watch snapshot and typed provider observation | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::v2_reconcile_uses_synchronized_absence_and_validates_fence_before_io
    pub fn synced_pool(&self, pool_name: &str) -> Option<Option<DynamicObject>> {
        self.0.synced_pool(pool_name)
    }

    // formal: blocked — Return the original synchronized template lookup. | Kubernetes Watch snapshot and typed provider observation | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::v2_reconcile_uses_synchronized_absence_and_validates_fence_before_io
    pub fn synced_template(&self, template_name: &str) -> Option<Option<DynamicObject>> {
        self.0.synced_template(template_name)
    }

    // formal: blocked — Use the same template name and expected deletion UID. | Kubernetes Watch snapshot and exact UID lookup | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_uses_the_watch_cache_and_issues_one_get
    pub fn is_template_deleting(&self, template_name: &str, expected_uid: Option<&str>) -> bool {
        self.0.is_template_deleting(template_name, expected_uid)
    }

    // formal: blocked — Use the same pool name and retained removal UID. | Kubernetes Watch snapshot and retained removal UID | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_uses_the_watch_cache_and_issues_one_get
    pub fn saw_pool_removed(&self, pool_name: &str, expected_uid: Option<&str>) -> bool {
        self.0.saw_pool_removed(pool_name, expected_uid)
    }

    // formal: blocked — Use the same template name and retained removal UID. | Kubernetes Watch snapshot and retained removal UID | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_uses_the_watch_cache_and_issues_one_get
    pub fn saw_template_removed(&self, template_name: &str, expected_uid: Option<&str>) -> bool {
        self.0.saw_template_removed(template_name, expected_uid)
    }

    // formal: blocked — Return the original isolation-profile lookup. | Kubernetes Watch snapshot and ordered policy lookup | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::steady_state_select_inventory_and_static_netpol_execute_zero_http_and_zero_lists
    pub fn get_static_netpol(&self, isolation_profile_sha256: &str) -> Option<CachedStaticNetPol> {
        self.0.get_static_netpol(isolation_profile_sha256)
    }

    // formal: no decision — Clone the original change notification.
    pub fn changed(&self) -> Arc<Notify> {
        self.0.changed()
    }

    // formal: blocked — Use the original three synchronization flags. | Tokio Watch snapshot | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
    pub fn is_synced(&self) -> bool {
        self.0.is_synced()
    }

    // formal: blocked — Return the original health counters and snapshot flags. | Tokio Watch snapshot and atomic counters | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::reflector_handles_bookmark_410_gone_and_live_delta_events_without_dropping_snapshot
    pub fn health(&self) -> ReflectorHealth {
        self.0.health()
    }

    // formal: blocked — Apply the original ready-spare decision to the same live pool status. | Kubernetes Watch snapshot and checked status selection | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::steady_state_select_inventory_and_static_netpol_execute_zero_http_and_zero_lists
    pub fn select_cached(&self, config_sha256: &str) -> Option<NativePoolBinding> {
        self.0.select(config_sha256, |status| {
            status.has_ready_spare().then(|| status.binding.clone())
        })
    }

    // formal: blocked — Return the original binding for a live pool with either replica target. | Kubernetes Watch snapshot and checked status selection | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::steady_state_select_inventory_and_static_netpol_execute_zero_http_and_zero_lists
    pub fn select_cached_any(&self, config_sha256: &str) -> Option<NativePoolBinding> {
        self.0
            .select(config_sha256, |status| Some(status.binding.clone()))
    }

    // formal: blocked — Use the original pool name to order the same live cached statuses. | Kubernetes Watch snapshot and ordered inventory | Preserve the original input and result. | agent_sandbox::pool::reflector_cache_tests::steady_state_select_inventory_and_static_netpol_execute_zero_http_and_zero_lists
    pub fn inventory_cached(&self) -> Vec<NativePoolStatus> {
        self.0
            .inventory_cached(|left, right| left.binding.name.cmp(&right.binding.name))
    }
}
