//! Thin integration bridge from Layer-3 `NativePoolControlV2` (`WP-1`) to
//! `WP-2`'s `NativePoolControlV2Port`.
//!
//! Normalizes `DeterministicKeyTree::pool_claim_name` (48-hex) to the full
//! Kubernetes `cma-claim-<48-hex>` DNS label, forwards `expected_claim_key`
//! on aborted-claim quiescence cleanup, and translates `Arc<Notify>` cache
//! notifications into a monotonic `tokio::sync::watch::Receiver<u64>`.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode};
use layer3_adapter::{
    agent_sandbox::{
        AbortedClaimAbsence as L3AbortedClaimAbsence, CachedPoolView as L3CachedPoolView,
        DetachedHomeAuthority as L3DetachedHomeAuthority, NativePoolBinding, NativePoolClaimRequest,
        NativePoolControlV2, V2ClaimFence as L3V2ClaimFence, V2ClaimRequest as L3V2ClaimRequest,
    },
    AdapterError,
};
use tokio::{
    runtime::Handle,
    sync::watch,
    task::JoinHandle,
};

use super::adapter_contract::{
    AbortedClaimAbsence, CachedPoolView, DetachedHomeAuthority, NativePoolControlV2Port,
    V2ClaimRequest,
};

const DEFAULT_CLAIM_BIND_TIMEOUT: Duration = Duration::from_secs(30);
const CLAIM_NAME_PREFIX: &str = "cma-claim-";

/// Normalizes a 48-hex `DeterministicKeyTree::pool_claim_name` (or an already
/// prefixed label) into the full Kubernetes `SandboxClaim` DNS label.
pub(crate) fn normalize_k8s_claim_name(raw: &str) -> String {
    if raw.starts_with(CLAIM_NAME_PREFIX) {
        raw.to_owned()
    } else {
        format!("{CLAIM_NAME_PREFIX}{raw}")
    }
}

/// Bridges `WP-1`'s `layer3_adapter::agent_sandbox::NativePoolControlV2` into
/// `WP-2`'s `NativePoolControlV2Port`.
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
        if let Some(view) = self.inner.get_cached_pool(pool_id) {
            return Ok(view.status.binding);
        }
        if let Some(binding) = self.inner.select_cached(pool_id) {
            return Ok(binding);
        }
        Err(AdapterError::Unavailable(format!(
            "warm pool `{pool_id}` binding not present in reflector cache"
        )))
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
        let mut fallback = None;
        for status in inventory {
            if status.binding.spec.image.uri != image {
                continue;
            }
            let Some(view) = self.inner.get_cached_pool(&status.binding.config_sha256) else {
                continue;
            };
            if view.deleting {
                continue;
            }
            let mode = infer_mode(&view);
            let projected = self.project_cached_view(&view, lane, mode);
            if status.has_ready_spare() {
                return Some(projected);
            }
            if fallback.is_none() {
                fallback = Some(projected);
            }
        }
        fallback
    }

    fn get_cached(&self, pool_id: &str) -> Option<CachedPoolView> {
        let view = self.inner.get_cached_pool(pool_id)?;
        if view.deleting {
            return None;
        }
        let mode = infer_mode(&view);
        Some(self.project_cached_view(&view, None, mode))
    }

    fn watch_changed(&self) -> watch::Receiver<u64> {
        self.watch_tx.subscribe()
    }

    async fn claim_and_adopt_once(
        &self,
        req: &V2ClaimRequest,
    ) -> layer3_adapter::Result<DetachedHomeAuthority> {
        if req.fence.pool_id != req.pool_id || req.fence.sandbox_id != req.sandbox_id {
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
        let k8s_claim_name = normalize_k8s_claim_name(&req.claim_name);
        let l3_req = L3V2ClaimRequest {
            claim: NativePoolClaimRequest {
                pool: binding,
                home: req.home_volume_request.clone(),
                runtime_generation: req.runtime_generation,
            },
            fence: L3V2ClaimFence {
                op_id: req.fence.op_id.clone(),
                op_fence: req.fence.op_fence,
                claim_key: req.fence.claim_key.clone(),
                claim_name: k8s_claim_name,
            },
            bind_timeout: self.bind_timeout,
        };
        let authority = self.inner.claim_and_adopt_once(&l3_req).await?;
        project_detached_authority(authority)
    }

    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        last_known_sandbox_name: Option<&str>,
    ) -> layer3_adapter::Result<AbortedClaimAbsence> {
        let k8s_claim_name = normalize_k8s_claim_name(claim_name);
        match self
            .inner
            .delete_aborted_claim_and_confirm_absent(
                &k8s_claim_name,
                expected_claim_key,
                last_known_sandbox_name,
            )
            .await?
        {
            L3AbortedClaimAbsence::ConfirmedAbsent => Ok(AbortedClaimAbsence::ConfirmedAbsent {
                evidence_id: format!("k8s-claim-absent:{k8s_claim_name}"),
            }),
            L3AbortedClaimAbsence::StillTerminating => Ok(AbortedClaimAbsence::StillTerminating),
        }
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
    let sandbox_name = authority
        .origin
        .claim
        .sandbox_name
        .clone()
        .ok_or_else(|| AdapterError::Unavailable("adopted claim has no assigned Sandbox".into()))?;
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
