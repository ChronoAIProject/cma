//! Fault-injectable in-memory double for `NativePoolControlV2` (`WarmPoolAdapter`).
//!
//! This double lets downstream tests in `cma` and `layer1-public`
//! exercise delayed convergence, `404`/`409`/`412` retries, partial apply, ABA fence rejection,
//! Watch disconnects, and 0-LIST invariants without a live cluster.
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

use super::reflector_cache::{CachedPoolView, PoolReflectorCache};
use super::v2_claim::{AbortedClaimAbsence, DetachedHomeAuthority, V2ClaimRequest};
use super::v2_control::{NativePoolControlV2, PoolReconcileSpec, PoolRemovalStatus};
use super::v2_trace::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite};
use super::{
    home_origin, model, rejected, static_netpol, unavailable, NativePoolBinding, NativePoolClaim,
    NativePoolHomeOrigin, NativePoolStatus, Result,
};
use crate::{AdapterError, HomeVolumeAttachment, HomeVolumeReceipt};

mod watch_fixture;

/// Provider faults that the in-memory pool adapter can simulate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MockWarmPoolFault {
    DelayedConvergence { ready_replicas: u32, observed: bool },
    Http404,
    Http409Conflict,
    Http412PreconditionFailed,
    PartialApply,
    WatchDisconnect,
    SupersededFence,
    ClaimStillTerminating,
    Custom(AdapterError),
}

#[derive(Clone, Debug)]
struct MockPoolEntry {
    view: CachedPoolView,
    removal_stage: u8,
}

#[derive(Clone, Debug)]
struct MockClaimEntry {
    claim_key: String,
    authority: DetachedHomeAuthority,
    deleting_attempts_remaining: u32,
}

#[derive(Default)]
struct MockState {
    namespace: String,
    deployment: String,
    next_uid: u64,
    next_rv: u64,
    pools: BTreeMap<String, MockPoolEntry>,
    claims: BTreeMap<String, MockClaimEntry>,
    reconcile_faults: VecDeque<MockWarmPoolFault>,
    claim_faults: VecDeque<MockWarmPoolFault>,
    cleanup_faults: VecDeque<MockWarmPoolFault>,
    retire_faults: VecDeque<MockWarmPoolFault>,
    reconcile_calls: Vec<PoolReconcileSpec>,
    claim_calls: Vec<String>,
    cleanup_calls: Vec<(String, String)>,
    retire_calls: Vec<String>,
    watch_disconnects: u64,
    list_calls: u64,
}

impl MockState {
    fn next_uid(&mut self, prefix: &str) -> String {
        self.next_uid += 1;
        format!("{prefix}-{}", self.next_uid)
    }

    fn next_rv(&mut self) -> String {
        self.next_rv += 1;
        self.next_rv.to_string()
    }
}

/// Fault-injectable fake implementation of `NativePoolControlV2` (`WarmPoolAdapter`).
#[derive(Clone)]
pub struct MockNativePoolControlV2 {
    state: Arc<Mutex<MockState>>,
    changed: Arc<Notify>,
}

/// Short name for the in-memory pool adapter.
pub type MockWarmPoolAdapter = MockNativePoolControlV2;

impl MockNativePoolControlV2 {
    pub fn new(namespace: impl Into<String>, deployment: impl Into<String>) -> Self {
        Self {
            state: Arc::new(Mutex::new(MockState {
                namespace: namespace.into(),
                deployment: deployment.into(),
                ..MockState::default()
            })),
            changed: Arc::new(Notify::new()),
        }
    }

    pub fn inject_reconcile_fault(&self, fault: MockWarmPoolFault) {
        self.state.lock().unwrap().reconcile_faults.push_back(fault);
    }

    pub fn inject_claim_fault(&self, fault: MockWarmPoolFault) {
        self.state.lock().unwrap().claim_faults.push_back(fault);
    }

    pub fn inject_cleanup_fault(&self, fault: MockWarmPoolFault) {
        self.state.lock().unwrap().cleanup_faults.push_back(fault);
    }

    pub fn inject_retire_fault(&self, fault: MockWarmPoolFault) {
        self.state.lock().unwrap().retire_faults.push_back(fault);
    }

    pub fn set_pool_readiness(&self, config_sha256: &str, ready_replicas: u32, observed: bool) {
        let mut state = self.state.lock().unwrap();
        let next_rv = state.next_rv();
        if let Some(entry) = state.pools.get_mut(config_sha256) {
            entry.view.status.ready_replicas = ready_replicas;
            entry.view.status.observed = observed;
            entry.view.pool_resource_version = next_rv;
        }
        drop(state);
        self.changed.notify_waiters();
    }

    pub fn seed_pool(&self, view: CachedPoolView) {
        let key = view.status.binding.config_sha256.clone();
        self.state.lock().unwrap().pools.insert(
            key,
            MockPoolEntry {
                view,
                removal_stage: 0,
            },
        );
        self.changed.notify_waiters();
    }

    pub fn simulate_watch_disconnect(&self) {
        self.state.lock().unwrap().watch_disconnects += 1;
        self.changed.notify_waiters();
    }

    pub fn set_claim_termination_polls(&self, claim_name: &str, polls: u32) {
        if let Some(entry) = self.state.lock().unwrap().claims.get_mut(claim_name) {
            entry.deleting_attempts_remaining = polls;
        }
    }

    pub fn reconcile_calls(&self) -> Vec<PoolReconcileSpec> {
        self.state.lock().unwrap().reconcile_calls.clone()
    }

    pub fn claim_calls(&self) -> Vec<String> {
        self.state.lock().unwrap().claim_calls.clone()
    }

    pub fn cleanup_calls(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().cleanup_calls.clone()
    }

    pub fn retire_calls(&self) -> Vec<String> {
        self.state.lock().unwrap().retire_calls.clone()
    }

    pub fn list_calls(&self) -> u64 {
        self.state.lock().unwrap().list_calls
    }

    pub fn watch_disconnect_count(&self) -> u64 {
        self.state.lock().unwrap().watch_disconnects
    }

    pub fn notify_watch_changed(&self) {
        self.changed.notify_waiters();
    }
}

#[async_trait::async_trait]
impl NativePoolControlV2 for MockNativePoolControlV2 {
    fn reflector_cache(&self) -> Option<&PoolReflectorCache> {
        None
    }

    fn select_cached(&self, config_sha256: &str) -> Option<NativePoolBinding> {
        self.state
            .lock()
            .unwrap()
            .pools
            .get(config_sha256)
            .filter(|e| !e.view.is_terminating() && e.view.status.has_ready_spare())
            .map(|e| e.view.status.binding.clone())
    }

    fn get_cached_pool(&self, config_sha256: &str) -> Option<CachedPoolView> {
        self.state
            .lock()
            .unwrap()
            .pools
            .get(config_sha256)
            .map(|e| e.view.clone())
    }

    fn inventory_cached(&self) -> Option<Vec<NativePoolStatus>> {
        let state = self.state.lock().unwrap();
        let mut items: Vec<_> = state
            .pools
            .values()
            .filter(|e| !e.view.is_terminating())
            .map(|e| e.view.status.clone())
            .collect();
        items.sort_by(|a, b| a.binding.name.cmp(&b.binding.name));
        Some(items)
    }

    fn watch_changed(&self) -> Option<Arc<Notify>> {
        Some(self.changed.clone())
    }

    async fn reconcile_pool_target_v2(
        &self,
        req: &PoolReconcileSpec,
        trace: &mut PoolReconcileTrace,
    ) -> Result<NativePoolStatus> {
        if req.target_replicas > 1000 {
            return Err(rejected("native warm pool target exceeds its bound"));
        }
        req.fence.validate()?;
        req.spec.validate()?;

        let mut state = self.state.lock().unwrap();
        state.reconcile_calls.push(req.clone());
        let fault = state.reconcile_faults.pop_front();
        if let Some(f) = fault.as_ref() {
            if !matches!(
                f,
                MockWarmPoolFault::DelayedConvergence { .. } | MockWarmPoolFault::PartialApply
            ) {
                return Err(map_mock_fault(&mut state, &self.changed, f.clone()));
            }
        }
        if let Some(refused) = state.pools.get(&req.config_sha256).and_then(|existing| {
            let view = &existing.view;
            let uid = Some(view.status.binding.uid.clone());
            PoolWriteDecision::refusal(uid, view.deleting, req.fence.op_fence, view.op_fence)
        }) {
            trace.pool = Some(refused);
            return Err(AdapterError::NativePoolTargetSuperseded);
        }
        let isolation_profile_sha256 = req
            .pod_policy
            .template_network_policy
            .as_ref()
            .map(static_netpol::isolation_profile_sha256)
            .transpose()?;
        let (ready_replicas, observed) = match &fault {
            Some(MockWarmPoolFault::DelayedConvergence {
                ready_replicas,
                observed,
            }) => (*ready_replicas, *observed),
            _ => (req.target_replicas, true),
        };
        let rv = state.next_rv();
        let status = if let Some(existing) = state.pools.get_mut(&req.config_sha256) {
            trace.writes_attempted.push(ProviderWrite::PoolPatch);
            existing.view.status.desired_replicas = req.target_replicas;
            existing.view.status.ready_replicas = ready_replicas;
            existing.view.status.observed = observed;
            existing.view.op_fence = Some(req.fence.op_fence);
            existing.view.pool_resource_version = rv;
            existing.view.status.clone()
        } else {
            let creates = [ProviderWrite::TemplateCreate, ProviderWrite::PoolCreate];
            trace.writes_attempted.extend(creates);
            let pool_uid = state.next_uid("mock-pool-uid");
            let template_uid = state.next_uid("mock-tmpl-uid");
            let template_rv = state.next_rv();
            let status = NativePoolStatus {
                binding: NativePoolBinding {
                    spec: req.spec.clone(),
                    pod_policy: req.pod_policy.clone(),
                    name: model::pool_name(&req.config_sha256),
                    uid: pool_uid,
                    template_name: model::template_name(&req.config_sha256),
                    template_uid,
                    config_sha256: req.config_sha256.clone(),
                },
                desired_replicas: req.target_replicas,
                ready_replicas,
                observed,
            };
            state.pools.insert(
                req.config_sha256.clone(),
                MockPoolEntry {
                    view: CachedPoolView {
                        status: status.clone(),
                        deleting: false,
                        template_deleting: false,
                        pool_resource_version: rv,
                        template_resource_version: template_rv,
                        op_fence: Some(req.fence.op_fence),
                        isolation_profile_sha256,
                    },
                    removal_stage: 0,
                },
            );
            status
        };
        let pool_uid = Some(status.binding.uid.clone());
        trace.pool = Some(PoolWriteDecision::Written { pool_uid });
        let partial = matches!(fault, Some(MockWarmPoolFault::PartialApply));
        drop(state);
        self.changed.notify_waiters();
        if partial {
            return Err(unavailable(
                "mock partial apply: transport lost after mutation",
            ));
        }
        Ok(status)
    }

    async fn claim_and_adopt_once(&self, req: &V2ClaimRequest) -> Result<DetachedHomeAuthority> {
        req.fence.validate()?;
        req.claim.validate()?;
        req.claim.pool.spec.validate()?;

        let mut state = self.state.lock().unwrap();
        state.claim_calls.push(req.fence.claim_name.clone());
        let expected = home_origin::v2_claim_name(
            &state.deployment,
            &req.claim.home.sandbox_id,
            req.claim.runtime_generation,
        );
        if req.fence.claim_name != expected {
            return Err(rejected(
                "mock warm pool v2 claim_name does not match deterministic claim key",
            ));
        }
        if let Some(fault) = state.claim_faults.pop_front() {
            return Err(map_mock_fault(&mut state, &self.changed, fault));
        }
        if let Some(existing) = state.claims.get(&req.fence.claim_name) {
            if existing.claim_key != req.fence.claim_key {
                return Err(rejected("mock v2 claim key mismatch on idempotent replay"));
            }
            return Ok(existing.authority.clone());
        }
        let claim_uid = state.next_uid("claim-uid");
        let claim_rv = state.next_rv();
        let sandbox_name = format!("warm-sbx-{}", state.next_uid);
        let sandbox_uid = state.next_uid("sbx-uid");
        let member_rv = state.next_rv();
        let pvc_uid = state.next_uid("pvc-uid");
        let claim = NativePoolClaim {
            request: req.claim.clone(),
            name: req.fence.claim_name.clone(),
            uid: claim_uid,
            resource_version: claim_rv,
            sandbox_name: Some(sandbox_name),
        };
        let origin = NativePoolHomeOrigin::new(claim, sandbox_uid, pvc_uid.clone());
        origin.validate_for(&state.namespace, &state.deployment, &req.claim.home)?;
        let receipt = HomeVolumeReceipt {
            native_authority: Some(Box::new(origin.clone())),
            volume_id: req.claim.home.volume_id.clone(),
            request_sha256: req.claim.home.computed_sha256(),
            storage_reference: origin.storage_reference()?,
            storage_generation: pvc_uid,
        };
        receipt.validate_for(&req.claim.home)?;
        let attachment = HomeVolumeAttachment {
            request: req.claim.home.clone(),
            receipt,
        };
        let isolation_profile_sha256 = req
            .claim
            .pool
            .pod_policy
            .template_network_policy
            .as_ref()
            .map(static_netpol::isolation_profile_sha256)
            .transpose()?;
        let authority = DetachedHomeAuthority {
            origin,
            attachment,
            member_resource_version: member_rv,
            isolation_profile_sha256,
            sandbox_ready: true,
        };
        state.claims.insert(
            req.fence.claim_name.clone(),
            MockClaimEntry {
                claim_key: req.fence.claim_key.clone(),
                authority: authority.clone(),
                deleting_attempts_remaining: 0,
            },
        );
        Ok(authority)
    }

    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        _last_known_sandbox_name: Option<&str>,
    ) -> Result<AbortedClaimAbsence> {
        let mut state = self.state.lock().unwrap();
        state
            .cleanup_calls
            .push((claim_name.to_owned(), expected_claim_key.to_owned()));
        if let Some(fault) = state.cleanup_faults.pop_front() {
            return match fault {
                MockWarmPoolFault::ClaimStillTerminating => {
                    Ok(AbortedClaimAbsence::StillTerminating)
                }
                other => Err(map_mock_fault(&mut state, &self.changed, other)),
            };
        }
        let Some(entry) = state.claims.get_mut(claim_name) else {
            return Ok(AbortedClaimAbsence::ConfirmedAbsent);
        };
        if entry.claim_key != expected_claim_key {
            return Err(rejected("mock aborted claim cleanup key mismatch"));
        }
        if entry.deleting_attempts_remaining > 0 {
            entry.deleting_attempts_remaining -= 1;
            return Ok(AbortedClaimAbsence::StillTerminating);
        }
        state.claims.remove(claim_name);
        Ok(AbortedClaimAbsence::ConfirmedAbsent)
    }

    async fn retire_pool_v2(
        &self,
        config_sha256: &str,
        expected_pool_uid: Option<&str>,
        expected_template_uid: Option<&str>,
    ) -> Result<PoolRemovalStatus> {
        let mut state = self.state.lock().unwrap();
        state.retire_calls.push(config_sha256.to_owned());
        if let Some(fault) = state.retire_faults.pop_front() {
            return Err(map_mock_fault(&mut state, &self.changed, fault));
        }
        let Some(entry) = state.pools.get_mut(config_sha256) else {
            return Ok(PoolRemovalStatus::Removed);
        };
        if expected_pool_uid.is_some_and(|uid| entry.view.status.binding.uid != uid)
            || expected_template_uid
                .is_some_and(|uid| entry.view.status.binding.template_uid != uid)
        {
            return Err(AdapterError::NativePoolBindingUidMismatch);
        }
        let outcome = match entry.removal_stage {
            0 => {
                entry.view.deleting = true;
                entry.removal_stage = 1;
                PoolRemovalStatus::PendingPoolDeletion
            }
            1 => {
                entry.removal_stage = 2;
                PoolRemovalStatus::PendingTemplateDeletion
            }
            _ => {
                state.pools.remove(config_sha256);
                PoolRemovalStatus::Removed
            }
        };
        drop(state);
        self.changed.notify_waiters();
        Ok(outcome)
    }
}

fn map_mock_fault(
    state: &mut MockState,
    changed: &Notify,
    fault: MockWarmPoolFault,
) -> AdapterError {
    match fault {
        MockWarmPoolFault::Http404 => AdapterError::NativePoolDefinitionAbsent {
            pool: true,
            template: true,
        },
        MockWarmPoolFault::Http409Conflict => unavailable("mock 409 conflict"),
        MockWarmPoolFault::Http412PreconditionFailed => unavailable("mock 412 precondition failed"),
        MockWarmPoolFault::PartialApply => unavailable("mock partial apply"),
        MockWarmPoolFault::WatchDisconnect => {
            state.watch_disconnects += 1;
            changed.notify_waiters();
            unavailable("mock watch disconnect")
        }
        MockWarmPoolFault::SupersededFence => AdapterError::NativePoolTargetSuperseded,
        MockWarmPoolFault::Custom(err) => err,
        MockWarmPoolFault::DelayedConvergence { .. } | MockWarmPoolFault::ClaimStillTerminating => {
            unavailable("mock transient fault")
        }
    }
}
