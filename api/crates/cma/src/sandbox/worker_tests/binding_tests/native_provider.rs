use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::store::native_pool_admission::MongoNativePoolAdmission;
use layer3_adapter::agent_sandbox::{
    NativePoolAdmissionFence, NativePoolAllocation, NativePoolBinding, NativePoolClaim,
    NativePoolClaimRequest, NativePoolCleanup, NativePoolConfiguration, NativePoolControl,
    NativePoolHomeOrigin, NativePoolMember, NativePoolSpec, NativePoolStatus,
};
use layer3_adapter::hosted::{
    with_hosted_attachment_identity, HostedAgentOpenSettings, HostedAttachmentIdentity,
    HostedBackend, HostedMutation, HostedMutationReceipt, InMemoryHostedBackend,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::{BootstrapRuntimeRequest, RotateCredentialRequest};
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{
    AdapterError, AgentSlot, ConversationChannel, ConversationUpdate, HomeVolumeAttachment,
    HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope, HomeVolumeStore, Result, RuntimeHandle,
    RuntimeImage, RuntimeObservation,
};

const MEMBER: &str = "binding-member";
const UID: &str = "binding-member-uid";
const PVC: &str = "binding-home-uid";
pub(super) const NATIVE_HANDLE: &str = "agent-sandbox:binding-member:binding-member-uid";

pub(super) struct NativeProvider {
    admission: MongoNativePoolAdmission,
    runtime: InMemoryHostedBackend,
    allocation: Mutex<Allocation>,
    pod: tokio::sync::Mutex<Option<RuntimeHandle>>,
    bootstraps: Mutex<Vec<(RuntimeHandle, BootstrapRuntimeRequest)>>,
    rotations: Mutex<Vec<(RuntimeHandle, RotateCredentialRequest)>>,
    attachments: Mutex<BTreeMap<AgentSlot, HostedAttachmentIdentity>>,
}

#[derive(Default)]
struct Allocation {
    claim: Option<NativePoolClaim>,
    home: Option<HomeVolumeAttachment>,
}

impl NativeProvider {
    pub(super) fn new(admission: MongoNativePoolAdmission) -> Self {
        Self {
            admission,
            runtime: InMemoryHostedBackend::default(),
            allocation: Mutex::default(),
            pod: tokio::sync::Mutex::default(),
            bootstraps: Mutex::default(),
            rotations: Mutex::default(),
            attachments: Mutex::default(),
        }
    }

    async fn pod(&self, handle: &RuntimeHandle) -> Result<RuntimeHandle> {
        if handle.as_str() != NATIVE_HANDLE {
            return Err(unavailable());
        }
        self.pod.lock().await.clone().ok_or_else(unavailable)
    }

    pub(super) fn bootstrap_requests(&self) -> Vec<(RuntimeHandle, BootstrapRuntimeRequest)> {
        self.bootstraps.lock().unwrap().clone()
    }

    pub(super) fn rotate_credential_requests(
        &self,
    ) -> Vec<(RuntimeHandle, RotateCredentialRequest)> {
        self.rotations.lock().unwrap().clone()
    }

    pub(super) async fn assert_agent_resources_removed(&self) {
        let pod = self.pod(&RuntimeHandle::new(NATIVE_HANDLE)).await.unwrap();
        let snapshot = self.runtime.snapshot(&pod).await.unwrap();
        assert!(snapshot.agents.is_empty());
        assert!(snapshot.worktrees.is_empty());
        assert!(snapshot.homes.is_empty());
    }
}

fn unavailable() -> AdapterError {
    AdapterError::Unavailable("fixture allocation is absent".into())
}

#[async_trait::async_trait]
impl HostedBackend for NativeProvider {
    async fn reserve_home_request(
        &self,
        _: &ProviderSandboxRequest,
        home: &HomeVolumeRequest,
    ) -> Result<HomeVolumeRequest> {
        let mut home = home.clone();
        home.scope = Some(self.admission.cold_pool_scope());
        Ok(home)
    }

    fn native_pools(&self) -> Option<&dyn NativePoolControl> {
        Some(self)
    }

    async fn select_native_pool(
        &self,
        request: &ProviderSandboxRequest,
        image: &RuntimeImage,
        home: &HomeVolumeRequest,
    ) -> Result<Option<NativePoolBinding>> {
        let mut pool = super::super::native_pool_tests::Pools::binding(home);
        assert_eq!(request.image.uri, image.uri);
        pool.spec.image.uri.clone_from(&image.uri);
        let identity = layer3_adapter::hosted::provider_request_identity(request)?;
        assert_eq!(identity.sandbox_id, home.sandbox_id);
        let allocation = NativePoolAllocation {
            sandbox_id: &identity.sandbox_id,
            generation: identity.generation,
            config_sha256: &pool.config_sha256,
        };
        let permit = self.admission.reserve(&allocation).await?;
        self.admission.selected(&permit, &pool).await?;
        Ok(Some(pool))
    }

    async fn provision(&self, _: ProviderSandboxRequest) -> Result<RuntimeHandle> {
        panic!("Binding Create must provision the admitted native Home")
    }

    async fn provision_with_home(
        &self,
        request: ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<RuntimeHandle> {
        self.verify(home).await?;
        *self.pod.lock().await = Some(self.runtime.provision(request).await?);
        Ok(RuntimeHandle::new(NATIVE_HANDLE))
    }

    async fn inventory(&self) -> Result<Vec<RuntimeObservation>> {
        let mut rows = self.runtime.inventory().await?;
        for row in &mut rows {
            assert_eq!(self.pod.lock().await.as_ref(), Some(&row.handle));
            row.handle = RuntimeHandle::new(NATIVE_HANDLE);
        }
        Ok(rows)
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<RuntimeObservation>> {
        let mut row = self
            .runtime
            .adopt(&self.pod(handle).await?, request)
            .await?;
        if let Some(row) = &mut row {
            row.handle = handle.clone();
        }
        Ok(row)
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame> {
        self.runtime
            .exchange(&self.pod(handle).await?, request)
            .await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> Result<HostedMutationReceipt> {
        let pod = self.pod(handle).await?;
        match request {
            HostedMutation::Bootstrap(request) => self
                .bootstraps
                .lock()
                .unwrap()
                .push((handle.clone(), request.clone())),
            HostedMutation::RotateCredential(request) => self
                .rotations
                .lock()
                .unwrap()
                .push((handle.clone(), request.clone())),
            _ => {}
        }
        let response = self.runtime.exchange_mutation(&pod, request).await?;
        if let (HostedMutation::OpenComplete(open), HostedMutationReceipt::OpenComplete(result)) =
            (request, &response)
        {
            let slot = open.request.resources.agent_id.clone();
            let identity = HostedAttachmentIdentity {
                runtime: pod,
                slot: slot.clone(),
                authority_fence: result.authority_fence,
                boot_id: open.provenance.as_ref().unwrap().runtime.boot_id.clone(),
                rt_op_id: result.receipt.rt_op_id.clone(),
                conversation_id: result.receipt.conversation_id.clone(),
                stream_id: None,
            };
            self.attachments.lock().unwrap().insert(slot, identity);
        }
        Ok(response)
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        authority_fence: u64,
        conversation: &str,
        path: &str,
        settings: HostedAgentOpenSettings,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        let pod = self.pod(handle).await?;
        let identity = self.attachments.lock().unwrap().get(slot).cloned().unwrap();
        assert_eq!(identity.runtime, pod);
        with_hosted_attachment_identity(
            identity,
            self.runtime.attach_agent(
                &pod,
                slot,
                authority_fence,
                conversation,
                path,
                settings,
                updates,
            ),
        )
        .await
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("retirement must release the exact native allocation through the outbox")
    }
}

#[async_trait::async_trait]
impl NativePoolControl for NativeProvider {
    fn plan(&self, _: &NativePoolSpec) -> Result<NativePoolConfiguration> {
        panic!("Binding Create must select an existing pool")
    }

    async fn configure_planned(
        &self,
        _: &NativePoolConfiguration,
        _: u32,
    ) -> Result<NativePoolStatus> {
        panic!("Binding Create must select an existing pool")
    }

    async fn inventory(&self) -> Result<Vec<NativePoolStatus>> {
        panic!("Binding Create must select the exact pool")
    }

    async fn resize(&self, _: &NativePoolBinding, _: u32) -> Result<NativePoolStatus> {
        panic!("Binding Create must preserve the pool target")
    }

    async fn claim(&self, _: &NativePoolClaimRequest) -> Result<NativePoolClaim> {
        panic!("ordinary Binding Create must use its numbered allocation key")
    }

    async fn claim_named(
        &self,
        request: &NativePoolClaimRequest,
        allocation_key: &str,
    ) -> Result<NativePoolClaim> {
        request.validate()?;
        assert_eq!(
            request.home.scope.as_ref(),
            self.allocation_scope().as_ref()
        );
        assert_eq!(
            allocation_key,
            layer2_core::DeterministicKeyTree::runtime_allocation_name(&request.home.sandbox_id),
        );
        let allocation = NativePoolAllocation {
            sandbox_id: &request.home.sandbox_id,
            generation: request.runtime_generation,
            config_sha256: &request.pool.config_sha256,
        };
        let prior = self.allocation.lock().unwrap().claim.clone();
        let (claim, permit) = if let Some(claim) = prior {
            (claim, None)
        } else {
            let permit = self
                .admission
                .reserve_named(&allocation, allocation_key)
                .await?;
            let claim = NativePoolClaim {
                request: request.clone(),
                name: "binding-claim".into(),
                uid: "binding-claim-uid".into(),
                resource_version: "1".into(),
                sandbox_name: Some(MEMBER.into()),
            };
            self.allocation.lock().unwrap().claim = Some(claim.clone());
            (claim, Some(permit))
        };
        assert_eq!(&claim.request, request);
        self.admission
            .claimed_named(
                &allocation,
                allocation_key,
                &request.pool,
                permit.as_deref(),
            )
            .await?;
        Ok(claim)
    }

    async fn observe_claim(&self, claim: &NativePoolClaim) -> Result<NativePoolClaim> {
        assert_eq!(self.allocation.lock().unwrap().claim.as_ref(), Some(claim));
        Ok(claim.clone())
    }

    async fn adopt_home(&self, claim: &NativePoolClaim) -> Result<HomeVolumeAttachment> {
        let mut state = self.allocation.lock().unwrap();
        assert_eq!(state.claim.as_ref(), Some(claim));
        let request = &claim.request.home;
        let attachment = state.home.get_or_insert_with(|| HomeVolumeAttachment {
            request: request.clone(),
            receipt: HomeVolumeReceipt {
                volume_id: request.volume_id.clone(),
                request_sha256: request.computed_sha256(),
                storage_reference: format!("home-{MEMBER}"),
                storage_generation: PVC.into(),
                native_authority: Some(Box::new(NativePoolHomeOrigin::new(
                    claim.clone(),
                    UID.into(),
                    PVC.into(),
                ))),
            },
        });
        attachment.validate_for(&request.sandbox_id)?;
        Ok(attachment.clone())
    }

    async fn plan_cleanup(&self, original: &NativePoolCleanup) -> Result<NativePoolCleanup> {
        original.validate()?;
        assert_eq!(self.allocation.lock().unwrap().claim, original.claim);
        assert_eq!(
            original.members,
            [NativePoolMember::new(
                MEMBER.into(),
                UID.into(),
                Some(PVC.into())
            )],
        );
        Ok(original.clone())
    }

    async fn cleanup(&self, original: &NativePoolCleanup) -> Result<()> {
        self.plan_cleanup(original).await?;
        let pod = self.pod(&RuntimeHandle::new(NATIVE_HANDLE)).await?;
        self.runtime.teardown(&pod).await?;
        *self.pod.lock().await = None;
        *self.allocation.lock().unwrap() = Allocation::default();
        Ok(())
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for NativeProvider {
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        Some(self.admission.cold_pool_scope())
    }

    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
        Ok(self
            .allocation
            .lock()
            .unwrap()
            .home
            .iter()
            .cloned()
            .collect())
    }

    async fn prepare(&self, _: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
        panic!("native Claim adoption must provide the Home receipt")
    }

    async fn verify(&self, home: &HomeVolumeAttachment) -> Result<()> {
        assert_eq!(self.allocation.lock().unwrap().home.as_ref(), Some(home));
        home.validate_for(&home.request.sandbox_id)
    }

    async fn remove(&self, _: &HomeVolumeRequest, _: Option<&HomeVolumeReceipt>) -> Result<()> {
        panic!("native Home must be collected with its original Claim")
    }

    async fn confirm_allocation_absent(&self, home: &HomeVolumeAttachment) -> Result<()> {
        home.validate_for(&home.request.sandbox_id)?;
        assert_eq!(home.receipt.storage_generation, PVC);
        assert!(self.allocation.lock().unwrap().home.is_none());
        assert!(self.allocation.lock().unwrap().claim.is_none());
        assert!(self.pod.lock().await.is_none());
        Ok(())
    }
}
