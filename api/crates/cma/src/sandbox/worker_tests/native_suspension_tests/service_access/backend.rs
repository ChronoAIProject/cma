use super::super::super::*;
use super::super::NativeBackend;
use super::pool::MongoNativePool;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::worker::credential_rotation::CredentialReceiverProof;
use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceTarget};
use crate::sandbox::worker::SandboxReceiverCustody;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::WorkScope;
use layer3_adapter::agent_sandbox::{NativePoolBinding, NativePoolControl};
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{HomeVolumeAttachment, HomeVolumeRequest};

pub(super) struct ScopedNativeBackend {
    pub(super) inner: NativeBackend,
    pub(super) pool: Arc<MongoNativePool>,
}

#[async_trait::async_trait]
impl layer3_adapter::hosted::HostedBackend for ScopedNativeBackend {
    fn retained_startup_policy(
        &self,
    ) -> Option<&dyn layer3_adapter::hosted::HostedRetainedStartupPolicy> {
        self.inner.retained_startup_policy()
    }

    fn native_pools(&self) -> Option<&dyn NativePoolControl> {
        Some(self.pool.as_ref())
    }

    async fn select_native_pool(
        &self,
        _: &layer3_adapter::provider::ProviderSandboxRequest,
        _: &layer3_adapter::RuntimeImage,
        home: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<Option<NativePoolBinding>> {
        Ok(Some(
            crate::sandbox::worker_tests::native_pool_tests::Pools::binding(home),
        ))
    }

    async fn run_recovery_command(
        &self,
        handle: &RuntimeHandle,
        command: &layer3_adapter::hosted::RuntimeRecoveryCommand,
    ) -> layer3_adapter::Result<Vec<u8>> {
        self.inner.run_recovery_command(handle, command).await
    }

    async fn suspend_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        proof: &layer3_adapter::hosted::NonexecutingRuntimeProof,
    ) -> layer3_adapter::Result<()> {
        self.inner
            .suspend_nonexecuting_runtime(handle, request, home, proof)
            .await
    }

    async fn inspect_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> layer3_adapter::Result<Option<layer3_adapter::hosted::NonexecutingRuntimeProof>> {
        self.inner
            .inspect_nonexecuting_runtime(handle, request, home)
            .await
    }

    async fn reserve_home_request(
        &self,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
        home: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeRequest> {
        let mut reserved = self.inner.reserve_home_request(request, home).await?;
        if reserved.scope.is_none() {
            reserved.scope = Some(self.pool.scope.clone());
        }
        Ok(reserved)
    }

    async fn upgrade_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &layer3_adapter::provider::ProviderSandboxRequest,
        next: &layer3_adapter::provider::ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        self.inner
            .upgrade_with_home(handle, previous, next, home)
            .await
    }

    async fn provision(
        &self,
        request: layer3_adapter::provider::ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<layer3_adapter::RuntimeObservation>> {
        self.inner.inventory().await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeObservation>> {
        self.inner.adopt(handle, request).await
    }

    async fn reclaim(
        &self,
        observation: &layer3_adapter::RuntimeObservation,
    ) -> layer3_adapter::Result<()> {
        self.inner.reclaim(observation).await
    }

    async fn suspend(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
    ) -> layer3_adapter::Result<()> {
        self.inner.suspend(handle, request).await
    }

    async fn verify_suspended(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
        for_retirement: bool,
    ) -> layer3_adapter::Result<()> {
        self.inner
            .verify_suspended(handle, request, for_retirement)
            .await
    }

    async fn resume(
        &self,
        handle: &RuntimeHandle,
        previous: &layer3_adapter::provider::ProviderSandboxRequest,
        next: &layer3_adapter::provider::ProviderSandboxRequest,
    ) -> layer3_adapter::Result<()> {
        self.inner.resume(handle, previous, next).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: layer3_adapter::wire::RequestFrame,
    ) -> layer3_adapter::Result<layer3_adapter::wire::ResponseFrame> {
        self.inner.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::hosted::HostedMutation,
    ) -> layer3_adapter::Result<layer3_adapter::hosted::HostedMutationReceipt> {
        self.inner.exchange_mutation(handle, request).await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &layer3_adapter::AgentSlot,
        authority_fence: u64,
        conversation_id: &str,
        worktree_path: &str,
        settings: layer3_adapter::hosted::HostedAgentOpenSettings,
        updates: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        self.inner
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation_id,
                worktree_path,
                settings,
                updates,
            )
            .await
    }

    async fn prepare_runtime_transition(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
        operation_id: &str,
        action: layer3_adapter::RuntimeTransitionAction,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeTransitionPermit> {
        let generation = request
            .metadata
            .get("cma/runtime-generation")
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| {
                layer3_adapter::AdapterError::Rejected("runtime generation is absent".into())
            })?;
        Ok(layer3_adapter::RuntimeTransitionPermit {
            runtime: handle.clone(),
            generation,
            controller_uid: "original-uid".into(),
            resource_version: self.inner.proof_revision.load(Ordering::SeqCst).to_string(),
            operation_id: operation_id.into(),
            action,
        })
    }

    async fn suspend_with_permit(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
        _permit: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.inner.suspend(handle, request).await
    }

    async fn resume_with_permit(
        &self,
        handle: &RuntimeHandle,
        previous: &layer3_adapter::provider::ProviderSandboxRequest,
        next: &layer3_adapter::provider::ProviderSandboxRequest,
        _home: Option<&HomeVolumeAttachment>,
        _permit: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.inner.resume(handle, previous, next).await
    }

    async fn fence_runtime_transition(
        &self,
        _handle: &RuntimeHandle,
        _permit: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        Ok(())
    }

    async fn teardown_retained(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown_retained(handle).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}

pub(super) struct Receiver {
    pub(super) store: Arc<MongoSandboxStore>,
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for Receiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        if scope.member_instance_id != claim.lease.owner_member {
            return Ok(None);
        }
        let expected = match claim.lease.op_kind {
            MajorOpKind::ProvisionSandbox => {
                if self.store.core().confirm_unbound_cold_create(claim).await? {
                    return Ok(Some(SandboxOperationAuthority::UndispatchedCreate {
                        valid_until: tokio::time::Instant::now() + Duration::from_secs(5),
                    }));
                }
                let Some(parent) = self.store.read_executing_create(claim).await? else {
                    return Ok(None);
                };
                let (Some(binding), Some(home)) = (
                    parent.runtime.as_ref(),
                    parent.lifecycle.home.and_then(|home| home.attachment()),
                ) else {
                    return Ok(None);
                };
                let Some(boot_id) = binding.boot_id.as_ref() else {
                    return Ok(None);
                };
                (
                    binding.runtime_id.clone(),
                    RuntimeIdentity {
                        sandbox_id: claim.sandbox_id.to_string(),
                        generation: claim.runtime_generation,
                        home_identity: home.identity().unwrap(),
                        boot_id: boot_id.clone(),
                    },
                )
            }
            MajorOpKind::PauseSandbox => {
                let QuiescenceTarget::RetainedRuntime {
                    runtime_id,
                    boot_id,
                    home_identity,
                } = &claim.quiescence_target
                else {
                    return Ok(None);
                };
                (
                    runtime_id.clone(),
                    RuntimeIdentity {
                        sandbox_id: claim.sandbox_id.to_string(),
                        generation: claim.runtime_generation,
                        home_identity: home_identity.clone(),
                        boot_id: boot_id.clone(),
                    },
                )
            }
            MajorOpKind::ReviveSandbox => {
                let Some(dispatch) = self.store.read_revive_receiver_dispatch(claim).await? else {
                    return Ok(None);
                };
                (
                    dispatch.runtime_id,
                    RuntimeIdentity {
                        sandbox_id: claim.sandbox_id.to_string(),
                        generation: claim.runtime_generation,
                        home_identity: dispatch.home_identity,
                        boot_id: dispatch.boot_id,
                    },
                )
            }
            _ => return Ok(None),
        };
        Ok(Some(SandboxOperationAuthority::Receiver(
            ConfirmedSandboxReceiver {
                handle: RuntimeHandle::new(&expected.0),
                acknowledgement: SandboxOwnerAcknowledgement {
                    owner: SandboxTransportOwner {
                        protocol: OWNER_PROTOCOL_VERSION,
                        runtime: expected.1,
                        epoch: claim.owner_epoch,
                        instance_id: claim.lease.owner_member.clone(),
                    },
                },
                valid_until: tokio::time::Instant::now() + Duration::from_secs(5),
                lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
            },
        )))
    }

    async fn confirm_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        owner_epoch: u64,
    ) -> Result<Option<CredentialReceiverProof>, SandboxStoreError> {
        let owner_epoch = if owner_epoch > 0 {
            owner_epoch
        } else {
            let Some(grant) = self
                .store
                .reserve_active_credential_receiver(
                    scope,
                    sandbox,
                    owner_epoch,
                    crate::store::ActiveReceiverPurpose::CredentialDelivery,
                )
                .await?
            else {
                return Ok(None);
            };
            grant.owner_epoch
        };
        let (Some(binding), Some(home)) = (
            sandbox.runtime.as_ref(),
            sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment()),
        ) else {
            return Ok(None);
        };
        let (Some(generation), Some(boot_id)) =
            (binding.provision_generation, binding.boot_id.as_ref())
        else {
            return Ok(None);
        };
        let runtime = RuntimeIdentity {
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: home.identity().unwrap(),
            boot_id: boot_id.clone(),
        };
        Ok(Some(CredentialReceiverProof {
            runtime: runtime.clone(),
            owner_epoch,
            receiver: ConfirmedSandboxReceiver {
                handle: RuntimeHandle::new(&binding.runtime_id),
                acknowledgement: SandboxOwnerAcknowledgement {
                    owner: SandboxTransportOwner {
                        protocol: OWNER_PROTOCOL_VERSION,
                        runtime,
                        epoch: owner_epoch,
                        instance_id: scope.member_instance_id.to_owned(),
                    },
                },
                valid_until: tokio::time::Instant::now() + Duration::from_secs(5),
                lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
            },
        }))
    }
}
