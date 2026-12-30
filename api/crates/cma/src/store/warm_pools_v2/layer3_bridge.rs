//! Adapts the Layer 3 `NativePoolControlV2` to the store's
//! `NativePoolControlV2Port`.
//!
//! Normalizes `DeterministicKeyTree::pool_claim_name` (48-hex) to the full
//! Kubernetes `cma-claim-<48-hex>` DNS label, forwards `expected_claim_key`
//! on aborted-claim quiescence cleanup, and translates `Arc<Notify>` cache
//! notifications into a monotonic `tokio::sync::watch::Receiver<u64>`.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use cma_pools::selection::prefer_cached_pool;
use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode};
use layer3_adapter::{
    agent_sandbox::{
        AbortedClaimAbsence as L3AbortedClaimAbsence, AbortedClaimCheckpoint,
        CachedPoolView as L3CachedPoolView, DetachedHomeAuthority as L3DetachedHomeAuthority,
        NativePoolBinding, NativePoolClaimRequest, NativePoolControl, NativePoolControlV2,
        NativePoolSpec, V2ClaimRequest as L3V2ClaimRequest,
    },
    AdapterError, HomeVolumePolicy, SandboxCapacity,
};
use mongodb::bson::doc;
use tokio::{runtime::Handle, sync::watch, task::JoinHandle};

use super::adapter_contract::{
    AbortedClaimAbsence, CachedPoolView, DetachedHomeAuthority, NativePoolControlV2Port,
    V2ClaimRequest,
};
use super::{MongoWarmPoolV2Store, WarmPoolV2StoreError};

const DEFAULT_CLAIM_BIND_TIMEOUT: Duration = Duration::from_secs(30);
const CLAIM_NAME_PREFIX: &str = "cma-claim-";

pub(crate) fn cached_create_pool(
    cache: &dyn NativePoolControlV2Port,
    pools: &dyn NativePoolControl,
    image: &str,
    capacity: SandboxCapacity,
    home: &HomeVolumePolicy,
) -> layer3_adapter::Result<Option<CachedPoolView>> {
    // The provider definition digest binds image, CPU, memory, and Home/Pod policy.
    let plan = pools.plan(&NativePoolSpec {
        cold_canary: false,
        generation: 0,
        image: layer3_adapter::released_image(image.to_owned()),
        cpu_millis: capacity.cpu_millis,
        memory_mib: capacity.memory_mib,
        home: home.clone(),
    })?;
    // Prefer matching across all live generations (highest ready generation wins) before
    // falling back to direct gen-0 lookup for test doubles that only implement get_cached.
    Ok(cache
        .select_cached_matching(&plan.spec, &plan.pod_policy)
        .or_else(|| cache.get_cached(&plan.config_sha256)))
}

/// Normalizes a 48-hex `DeterministicKeyTree::pool_claim_name` (or an already
/// prefixed label) into the full Kubernetes `SandboxClaim` DNS label.
pub(crate) fn normalize_k8s_claim_name(raw: &str) -> String {
    if raw.starts_with(CLAIM_NAME_PREFIX) {
        raw.to_owned()
    } else {
        format!("{CLAIM_NAME_PREFIX}{raw}")
    }
}

/// Implements the store's pool port using
/// `layer3_adapter::agent_sandbox::NativePoolControlV2`.
pub(crate) struct Layer3WarmPoolBridge {
    inner: Arc<dyn NativePoolControlV2>,
    bind_timeout: Duration,
    watch_tx: watch::Sender<u64>,
    forwarder: Mutex<Option<JoinHandle<()>>>,
}

impl Layer3WarmPoolBridge {
    pub(crate) fn new(inner: Arc<dyn NativePoolControlV2>) -> Self {
        let (watch_tx, _) = watch::channel(0_u64);
        let forwarder = inner.watch_changed().and_then(|notify| {
            let tx = watch_tx.clone();
            Handle::try_current().ok().map(|handle| {
                handle.spawn(async move {
                    let mut generation = 0_u64;
                    loop {
                        notify.notified().await;
                        generation = generation.wrapping_add(1);
                        if tx.send(generation).is_err() {
                            break;
                        }
                    }
                })
            })
        });
        Self {
            inner,
            bind_timeout: DEFAULT_CLAIM_BIND_TIMEOUT,
            watch_tx,
            forwarder: Mutex::new(forwarder),
        }
    }

    pub(crate) fn into_port(self) -> Arc<dyn NativePoolControlV2Port> {
        Arc::new(self)
    }

    fn resolve_binding(&self, pool_id: &str) -> layer3_adapter::Result<NativePoolBinding> {
        self.inner
            .get_cached_pool(pool_id)
            .filter(|view| !view.is_terminating())
            .map(|view| view.status.binding)
            .ok_or_else(|| {
                AdapterError::Unavailable(format!(
                    "warm pool `{pool_id}` binding not present in reflector cache"
                ))
            })
    }

    fn project_cached_view(
        &self,
        view: &L3CachedPoolView,
        lane: Option<WarmPoolLane>,
        mode: WarmPoolMode,
    ) -> CachedPoolView {
        let observed_at_ms = self
            .inner
            .reflector_cache()
            .and_then(|cache| i64::try_from(cache.health().last_sync_at_ms).ok())
            .unwrap_or_else(now_ms);
        CachedPoolView {
            pool_id: view.status.binding.config_sha256.clone(),
            template_name: view.status.binding.template_name.clone(),
            pool_uid: (!view.status.binding.uid.is_empty())
                .then(|| view.status.binding.uid.clone()),
            template_uid: (!view.status.binding.template_uid.is_empty())
                .then(|| view.status.binding.template_uid.clone()),
            image: view.status.binding.spec.image.uri.clone(),
            lane,
            mode,
            spec_replicas: view.status.desired_replicas,
            ready_replicas: view.status.ready_replicas,
            op_fence: view.op_fence.unwrap_or(0),
            observed_at_ms,
        }
    }
}

impl Drop for Layer3WarmPoolBridge {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.forwarder.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

#[async_trait::async_trait]
impl NativePoolControlV2Port for Layer3WarmPoolBridge {
    fn select_cached(&self, image: &str, lane: Option<WarmPoolLane>) -> Option<CachedPoolView> {
        let inventory = self.inner.inventory_cached()?;
        let mut best: Option<((bool, u64), CachedPoolView)> = None;
        for status in inventory {
            if status.binding.spec.image.uri != image {
                continue;
            }
            let Some(view) = self.inner.get_cached_pool(&status.binding.config_sha256) else {
                continue;
            };
            if view.is_terminating() {
                continue;
            }
            let rank = (status.has_ready_spare(), status.binding.spec.generation);
            if prefer_cached_pool(rank.0, rank.1, best.as_ref().map(|(rank, _)| *rank)) {
                let mode = infer_mode(&view);
                best = Some((rank, self.project_cached_view(&view, lane, mode)));
            }
        }
        best.map(|(_, view)| view)
    }
    fn get_cached(&self, pool_id: &str) -> Option<CachedPoolView> {
        let view = self.inner.get_cached_pool(pool_id)?;
        if view.is_terminating() || view.status.binding.config_sha256 != pool_id {
            return None;
        }
        let mode = infer_mode(&view);
        Some(self.project_cached_view(&view, None, mode))
    }

    fn select_cached_matching(
        &self,
        spec: &NativePoolSpec,
        pod_policy: &layer3_adapter::agent_sandbox::NativePoolPodPolicy,
    ) -> Option<CachedPoolView> {
        let inventory = self.inner.inventory_cached()?;
        let mut best: Option<((bool, u64), CachedPoolView)> = None;
        for status in inventory {
            if !status.binding.spec.same_logical_shape(spec)
                || &status.binding.pod_policy != pod_policy
            {
                continue;
            }
            let Some(view) = self.inner.get_cached_pool(&status.binding.config_sha256) else {
                continue;
            };
            if view.is_terminating() {
                continue;
            }
            let rank = (status.has_ready_spare(), status.binding.spec.generation);
            if prefer_cached_pool(rank.0, rank.1, best.as_ref().map(|(rank, _)| *rank)) {
                let mode = infer_mode(&view);
                best = Some((rank, self.project_cached_view(&view, None, mode)));
            }
        }
        best.map(|(_, view)| view)
    }

    fn watch_changed(&self) -> watch::Receiver<u64> {
        self.watch_tx.subscribe()
    }

    async fn claim_and_adopt_once(
        &self,
        req: &V2ClaimRequest,
    ) -> layer3_adapter::Result<DetachedHomeAuthority> {
        if req.authority.pool_id != req.pool_id
            || req.authority.sandbox_id != req.sandbox_id
            || req.home_volume_request.sandbox_id != req.sandbox_id
        {
            return Err(AdapterError::Rejected(
                "warm pool claim fence metadata does not match request identity".into(),
            ));
        }
        let binding = self.resolve_binding(&req.pool_id)?;
        if !req.template_name.is_empty() && binding.template_name != req.template_name {
            return Err(AdapterError::Rejected(
                "warm pool claim template does not match cached pool binding".into(),
            ));
        }
        let mut fence = req.authority.fence.clone();
        fence.claim_name = normalize_k8s_claim_name(&fence.claim_name);
        let l3_req = L3V2ClaimRequest {
            wait_for_member_ready: req.wait_for_member_ready,
            claim: NativePoolClaimRequest {
                pool: binding,
                home: req.home_volume_request.clone(),
                runtime_generation: req.runtime_generation,
            },
            fence,
            bind_timeout: self.bind_timeout,
        };
        let authority = self.inner.claim_and_adopt_once(&l3_req).await?;
        project_detached_authority(authority)
    }

    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> layer3_adapter::Result<AbortedClaimAbsence> {
        let k8s_claim_name = normalize_k8s_claim_name(claim_name);
        match self
            .inner
            .delete_aborted_claim_and_confirm_absent(
                &k8s_claim_name,
                expected_claim_key,
                checkpoint,
            )
            .await?
        {
            L3AbortedClaimAbsence::ConfirmedAbsent { observed_claim_uid } => {
                let evidence_id = match observed_claim_uid.filter(|uid| !uid.is_empty()) {
                    Some(uid) => format!("k8s-claim-absent:{k8s_claim_name}:uid:{uid}"),
                    None => format!("k8s-claim-absent:{k8s_claim_name}"),
                };
                Ok(AbortedClaimAbsence::ConfirmedAbsent { evidence_id })
            }
            L3AbortedClaimAbsence::StillTerminating => Ok(AbortedClaimAbsence::StillTerminating),
            L3AbortedClaimAbsence::NeedsCheckpoint(next) => {
                Ok(AbortedClaimAbsence::NeedsCheckpoint(next))
            }
        }
    }
}

impl MongoWarmPoolV2Store {
    /// A cache miss cannot switch allocation paths once V2 owns a Claim.
    pub(crate) async fn has_create_claim(
        &self,
        sandbox_id: &str,
    ) -> Result<bool, WarmPoolV2StoreError> {
        let claim = self
            .claim_leases
            .find_one(doc! {"sandbox_id": sandbox_id})
            .projection(doc! {"_id": 1})
            .await?;
        if claim.is_some() {
            return Ok(true);
        }
        // Detach deletes the lease and publishes the authority atomically.
        let detached = self
            .sandboxes
            .find_one(doc! {
                "_id": sandbox_id,
                "warm_pool_v2_detached_authority": {"$exists": true},
            })
            .projection(doc! {"_id": 1})
            .await?;
        Ok(detached.is_some())
    }
}

fn infer_mode(view: &L3CachedPoolView) -> WarmPoolMode {
    if view.status.desired_replicas == 0 {
        WarmPoolMode::OnDemandCold
    } else {
        WarmPoolMode::LaneDefault
    }
}

fn project_detached_authority(
    authority: L3DetachedHomeAuthority,
) -> layer3_adapter::Result<DetachedHomeAuthority> {
    let sandbox_name =
        authority.origin.claim.sandbox_name.clone().ok_or_else(|| {
            AdapterError::Unavailable("adopted claim has no assigned Sandbox".into())
        })?;
    let home_receipt = authority.attachment.receipt.clone();
    Ok(DetachedHomeAuthority {
        claim_name: authority.origin.claim.name,
        claim_uid: authority.origin.claim.uid,
        sandbox_name,
        sandbox_uid: authority.origin.sandbox_uid,
        pvc_name: home_receipt.storage_reference.clone(),
        pvc_uid: authority.origin.pvc_uid,
        pool_id: authority.origin.claim.request.pool.config_sha256,
        image: authority.origin.claim.request.pool.spec.image.uri,
        home_attachment: authority.attachment,
        home_receipt,
    })
}

fn now_ms() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use layer3_adapter::{
        agent_sandbox::{
            AgentSandboxClient, AgentSandboxConfig, MockNativePoolControlV2, PoolFenceMetadata,
            PoolReconcileSpec, PoolReconcileTrace,
        },
        HomeVolumeMode,
    };

    use super::*;

    #[tokio::test]
    async fn direct_create_pool_requires_exact_cpu_and_memory() {
        let config = AgentSandboxConfig {
            namespace: "fixture".into(),
            deployment: "fixture".into(),
            runtime_class: None,
            service_account: "fixture".into(),
            image_pull_secrets: Vec::new(),
            template_network_policy: None,
            template_fs_group_change_policy: None,
            native_claim_guard_enabled: false,
            native_resume_placement_enabled: false,
            runtime_startup_breaker_enabled: false,
            control_key: "x".repeat(32),
        };
        let kube = kube::Client::try_from(kube::Config::new("http://127.0.0.1:1".parse().unwrap()))
            .unwrap();
        let provider = AgentSandboxClient::new(kube, config, "fixture").unwrap();
        let pools = provider.warm_pools();
        let mock = Arc::new(MockNativePoolControlV2::new("fixture", "fixture"));
        let cache = Layer3WarmPoolBridge::new(mock.clone());
        let image = format!("example.invalid/runtime@sha256:{}", "a".repeat(64));
        let policy = HomeVolumePolicy {
            mode: HomeVolumeMode::NativeVctFullHomeV2,
            storage_class: "fixture".into(),
            capacity_gib: 10,
            template_name: String::new(),
            template_generation: String::new(),
        };
        let plan = pools
            .plan(&NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: layer3_adapter::released_image(image.clone()),
                cpu_millis: 1000,
                memory_mib: 3072,
                home: policy.clone(),
            })
            .unwrap();
        mock.reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: plan.config_sha256.clone(),
                spec: plan.spec,
                pod_policy: plan.pod_policy,
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "prepare-fixture".into(),
                    op_fence: 1,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();

        let select = |cpu_millis, memory_mib| {
            cached_create_pool(
                &cache,
                pools,
                &image,
                SandboxCapacity {
                    cpu_millis,
                    memory_mib,
                },
                &policy,
            )
            .unwrap()
        };
        assert_eq!(select(1000, 3072).unwrap().pool_id, plan.config_sha256);
        assert!(select(1000, 2048).is_none());
        assert!(select(500, 3072).is_none());
        assert!(select(500, 512).is_none());
        assert!(mock.claim_calls().is_empty());

        // A recreated generation (`generation: 1`) for the exact same shape must also resolve
        // from the watch cache while keeping mismatched CPU/memory shapes rejected.
        let plan_gen1 = pools
            .plan(&NativePoolSpec {
                cold_canary: false,
                generation: 1,
                image: layer3_adapter::released_image(image.clone()),
                cpu_millis: 1000,
                memory_mib: 4096,
                home: policy.clone(),
            })
            .unwrap();
        assert_ne!(plan_gen1.config_sha256, plan.config_sha256);
        mock.reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: plan_gen1.config_sha256.clone(),
                spec: plan_gen1.spec,
                pod_policy: plan_gen1.pod_policy,
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "prepare-fixture-gen1".into(),
                    op_fence: 2,
                    release_seq: 2,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();
        assert_eq!(select(1000, 4096).unwrap().pool_id, plan_gen1.config_sha256);
        assert!(select(500, 4096).is_none());
    }
}
