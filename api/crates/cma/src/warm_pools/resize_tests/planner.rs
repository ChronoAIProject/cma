use super::super::*;
use layer3_adapter::agent_sandbox::NativePoolDrainStatus;
use layer3_adapter::hosted::{HostedAgentOpenSettings, HostedBackend};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{
    AgentOpenReceipt, FencedReceipt, FencedRequest, RequestFrame, ResponseFrame,
};
use layer3_adapter::{AgentLaunch, ConversationChannel, ConversationUpdate, RuntimeHandle};

pub(in crate::warm_pools) struct PoolBackend<P>(pub(in crate::warm_pools) P);

#[async_trait]
impl<P: NativePoolControl + 'static> HostedBackend for PoolBackend<P> {
    fn native_pools(&self) -> Option<&dyn NativePoolControl> {
        Some(&self.0)
    }
    async fn provision(&self, _: ProviderSandboxRequest) -> layer3_adapter::Result<RuntimeHandle> {
        unreachable!("resizing a pool cannot provision an owned runtime")
    }
    async fn exchange(
        &self,
        _: &RuntimeHandle,
        _: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        unreachable!("resizing a pool cannot contact an owned runtime")
    }
    async fn open_agent(
        &self,
        _: &RuntimeHandle,
        _: FencedRequest<AgentLaunch>,
        _: Option<String>,
        _: HostedAgentOpenSettings,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<(ConversationChannel, FencedReceipt<AgentOpenReceipt>)> {
        unreachable!("resizing a pool cannot open an Agent")
    }
    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        unreachable!("resizing a pool cannot tear down an owned runtime")
    }
}

/// Plans any image; its inventory reports only the pools it was given.
#[derive(Clone, Default)]
pub(in crate::warm_pools::tests) struct Planner {
    pub(in crate::warm_pools::tests) inventory: Arc<Mutex<Vec<NativePoolStatus>>>,
    pub(in crate::warm_pools::tests) retiring: Arc<AtomicBool>,
    pub(in crate::warm_pools::tests) inventory_error: Arc<AtomicBool>,
    pub(in crate::warm_pools::tests) admission_observations: Arc<std::sync::atomic::AtomicUsize>,
    pub(in crate::warm_pools::tests) inventory_drift: Arc<AtomicBool>,
    pub(in crate::warm_pools::tests) bound_drift: Arc<AtomicBool>,
    pub(in crate::warm_pools::tests) superseded_target: Arc<AtomicBool>,
    pub(in crate::warm_pools::tests) retirement_absent: Arc<AtomicBool>,
    pub(in crate::warm_pools::tests) definitions_removed: Arc<AtomicBool>,
    pub(in crate::warm_pools::tests) drain_pending: Arc<AtomicBool>,
    pub(in crate::warm_pools::tests) retirement_calls: Arc<Mutex<Vec<RetirementCall>>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::warm_pools::tests) enum RetirementCall {
    Begin(String),
    CheckDefinitions(Vec<layer3_adapter::HomeVolumeAttachment>),
    Drain(String, NativePoolDrain),
}

impl Planner {
    pub(in crate::warm_pools::tests) fn binding(
        plan: &NativePoolConfiguration,
    ) -> NativePoolBinding {
        NativePoolBinding {
            spec: plan.spec.clone(),
            pod_policy: plan.pod_policy.clone(),
            name: format!("pool-{}", &plan.config_sha256[..8]),
            uid: format!("uid-{}", &plan.config_sha256[..8]),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: plan.config_sha256.clone(),
        }
    }
}

#[async_trait]
impl NativePoolControl for Planner {
    async fn recover_retirement_binding(
        &self,
        plan: &NativePoolConfiguration,
    ) -> layer3_adapter::Result<Option<NativePoolBinding>> {
        if self.retirement_absent.load(Ordering::SeqCst) {
            return Ok(None);
        }
        Ok(self
            .inventory
            .lock()
            .unwrap()
            .iter()
            .find(|entry| entry.binding.config_sha256 == plan.config_sha256)
            .map(|entry| entry.binding.clone()))
    }

    async fn begin_retirement(&self, binding: &NativePoolBinding) -> layer3_adapter::Result<()> {
        self.retirement_calls
            .lock()
            .unwrap()
            .push(RetirementCall::Begin(binding.uid.clone()));
        Ok(())
    }
    async fn retire_pool(
        &self,
        _: &NativePoolBinding,
        homes: &[layer3_adapter::HomeVolumeAttachment],
    ) -> layer3_adapter::Result<bool> {
        self.retirement_calls
            .lock()
            .unwrap()
            .push(RetirementCall::CheckDefinitions(homes.to_vec()));
        Ok(self.definitions_removed.load(Ordering::SeqCst))
    }
    async fn request_spare_drain(
        &self,
        binding: &NativePoolBinding,
        drain: &NativePoolDrain,
    ) -> layer3_adapter::Result<NativePoolDrainStatus> {
        self.retirement_calls
            .lock()
            .unwrap()
            .push(RetirementCall::Drain(
                binding.uid.clone(),
                NativePoolDrain {
                    homes: drain.homes.clone(),
                    claims: drain.claims.clone(),
                    terminal_claim_uids: drain.terminal_claim_uids.clone(),
                },
            ));
        Ok(if self.drain_pending.load(Ordering::SeqCst) {
            NativePoolDrainStatus::Pending
        } else {
            NativePoolDrainStatus::Confirmed
        })
    }

    fn plan(&self, spec: &NativePoolSpec) -> layer3_adapter::Result<NativePoolConfiguration> {
        let identity = serde_json::to_vec(spec).expect("spec serializes");
        Ok(NativePoolConfiguration {
            spec: spec.clone(),
            pod_policy: target().plan.pod_policy,
            namespace: "sandboxes".into(),
            deployment: "test".into(),
            config_sha256: format!("{:x}", Sha256::digest(identity)),
        })
    }
    async fn configure_planned(
        &self,
        _: &NativePoolConfiguration,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        unreachable!("seeding and startup never configure an unawaited pool")
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<NativePoolStatus>> {
        if self.inventory_error.swap(false, Ordering::SeqCst) {
            return Err(layer3_adapter::AdapterError::Unavailable(
                "synthetic read failure".into(),
            ));
        }
        if self.inventory_drift.load(Ordering::SeqCst) {
            return Err(layer3_adapter::AdapterError::NativePoolConfigurationDrift);
        }
        Ok(self.inventory.lock().unwrap().clone())
    }
    async fn observe_admitting_pool(
        &self,
        binding: &NativePoolBinding,
        _: &layer3_adapter::agent_sandbox::NativePoolTarget,
        fenced: bool,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        self.admission_observations.fetch_add(1, Ordering::SeqCst);
        if fenced && self.superseded_target.load(Ordering::SeqCst) {
            return Err(layer3_adapter::AdapterError::Rejected(
                "superseded target".into(),
            ));
        }
        if self.retiring.load(Ordering::SeqCst) {
            return Err(layer3_adapter::AdapterError::Rejected(
                "retiring pool".into(),
            ));
        }
        if self.bound_drift.load(Ordering::SeqCst) {
            return Err(layer3_adapter::AdapterError::NativePoolConfigurationDrift);
        }
        self.inventory
            .lock()
            .unwrap()
            .iter()
            .find(|status| &status.binding == binding)
            .cloned()
            .ok_or_else(|| layer3_adapter::AdapterError::Rejected("missing binding".into()))
    }
    async fn resize(
        &self,
        _: &NativePoolBinding,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        unreachable!("seeding and startup never resize an unawaited pool")
    }
    async fn claim(&self, _: &NativePoolClaimRequest) -> layer3_adapter::Result<NativePoolClaim> {
        unreachable!()
    }
    async fn observe_claim(&self, _: &NativePoolClaim) -> layer3_adapter::Result<NativePoolClaim> {
        unreachable!()
    }
    async fn adopt_home(
        &self,
        _: &NativePoolClaim,
    ) -> layer3_adapter::Result<layer3_adapter::HomeVolumeAttachment> {
        unreachable!()
    }
    async fn plan_cleanup(
        &self,
        _: &NativePoolCleanup,
    ) -> layer3_adapter::Result<NativePoolCleanup> {
        unreachable!()
    }
    async fn cleanup(&self, _: &NativePoolCleanup) -> layer3_adapter::Result<()> {
        unreachable!()
    }
}
