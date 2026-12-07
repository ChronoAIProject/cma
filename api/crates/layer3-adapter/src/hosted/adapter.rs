use std::collections::BTreeMap;
use std::sync::Arc;

use tokio::sync::{mpsc, Mutex};

use super::reply::{failure_error, operation_name, response_operation};
use super::{HostedAgentRuntime, HostedBackend, HostedDeployment};
use crate::wire::{RequestFrame, ResponseFrame};
use crate::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, AgentSlot, ConversationChannel,
    ConversationUpdate, DesktopConnectionHandle, ResourceReading, RuntimeAdoptionRequest,
    RuntimeHandle, RuntimeObservation, RuntimeProvisionRequest, SandboxAdapter, SandboxSpec,
};

#[path = "adapter_agent.rs"]
mod agent;
#[path = "adapter_agent_resources.rs"]
mod agent_resources;
#[path = "adapter_attachment.rs"]
mod attachment;
#[path = "adapter_context.rs"]
mod context;
#[path = "adapter_credential.rs"]
mod credential;
#[path = "adapter_exchange.rs"]
mod exchange;
#[path = "adapter_filesystem.rs"]
mod filesystem;
#[path = "adapter_finality.rs"]
mod finality;
#[path = "adapter_install.rs"]
mod install;
#[path = "adapter_nonexecuting.rs"]
mod nonexecuting;
#[path = "adapter_provider_tools.rs"]
mod provider_tools;
#[path = "adapter_runtime_identity.rs"]
mod runtime_identity;
#[path = "adapter_runtime.rs"]
mod runtime_lifecycle;
#[path = "adapter_workspace.rs"]
mod workspace;

pub(super) fn worktree_branch_operation<'a>(name: &str, branch: &'a str) -> Option<&'a str> {
    agent_resources::worktree_branch_operation(name, branch)
}

pub(super) fn validate_agent_resource_receipt(
    home: &str,
    plan: &crate::wire::v4::AgentResourcePlan,
    receipt: &crate::wire::v4::PreparedAgentResources,
    operation: Option<&str>,
) -> crate::Result<()> {
    agent_resources::validate_receipt(home, plan, receipt, operation)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RuntimeState {
    own_credential: bool,
    home_directory: String,
    provision: super::deployment::ProviderIdentity,
    home_volume: Option<Box<crate::HomeVolumeAttachment>>,
}

/// Shared hosted implementation of the complete sandbox lifecycle.
pub struct HostedAdapter {
    backend: Arc<dyn HostedBackend>,
    runtime: Arc<dyn HostedAgentRuntime>,
    deployment: HostedDeployment,
    native_runtime_images: BTreeMap<String, crate::RuntimeImage>,
    home_volumes: Option<Arc<dyn crate::HomeVolumeStore>>,
    channel_tools: Option<Arc<dyn super::HostedChannelToolSource>>,
    pub(super) access_tools: Option<Arc<dyn super::HostedAccessToolSource>>,
    provider_tools: Option<Arc<dyn super::HostedProviderToolSource>>,
    states: Mutex<BTreeMap<RuntimeHandle, RuntimeState>>,
    runtime_publications: std::sync::Mutex<BTreeMap<RuntimeHandle, std::sync::Weak<Mutex<()>>>>,
}

impl HostedAdapter {
    pub fn new(
        backend: Arc<dyn HostedBackend>,
        runtime: Arc<dyn HostedAgentRuntime>,
        deployment: HostedDeployment,
    ) -> Self {
        Self {
            backend,
            runtime,
            deployment,
            native_runtime_images: BTreeMap::new(),
            home_volumes: None,
            channel_tools: None,
            access_tools: None,
            provider_tools: None,
            states: Mutex::new(BTreeMap::new()),
            runtime_publications: Default::default(),
        }
    }

    pub fn deployment(&self) -> &HostedDeployment {
        &self.deployment
    }

    /// Admit an additional deployment-owned image for native cold allocation.
    /// The caller must verify the installed image's contract before registration.
    pub fn with_native_runtime_image(mut self, image: crate::RuntimeImage) -> crate::Result<Self> {
        super::validate_runtime_image(&image.uri)?;
        crate::runtime_bootstrap::admit_pool_image(&image)?;
        self.native_runtime_images.insert(image.uri.clone(), image);
        Ok(self)
    }

    async fn select_native_pool_request(
        &self,
        request: &RuntimeProvisionRequest,
        home: &crate::HomeVolumeRequest,
    ) -> crate::Result<Option<crate::agent_sandbox::NativePoolBinding>> {
        let rendered = self.deployment.render_request(request)?;
        if let Some(image) = &request.native_canary_image {
            return self
                .backend
                .select_native_canary_pool(&rendered, image, home)
                .await
                .map(Some);
        }
        let image = match self.native_runtime_images.get(&rendered.image.uri) {
            Some(image) => image.clone(),
            // An image of the admitted release carries this build's contract.
            None => request
                .released
                .as_ref()
                .and_then(|released| released.image(&rendered.image.uri))
                .unwrap_or_else(|| self.deployment.image.clone()),
        };
        self.backend
            .select_native_pool(&rendered, &image, home)
            .await
    }

    pub(crate) async fn run_recovery_command(
        &self,
        handle: &RuntimeHandle,
        command: &super::RuntimeRecoveryCommand,
    ) -> crate::Result<Vec<u8>> {
        self.backend.run_recovery_command(handle, command).await
    }

    pub fn with_home_volumes(mut self, store: Arc<dyn crate::HomeVolumeStore>) -> Self {
        self.home_volumes = Some(store);
        self
    }

    pub fn with_access_tools(mut self, source: Arc<dyn super::HostedAccessToolSource>) -> Self {
        self.access_tools = Some(source);
        self
    }

    pub fn with_channel_tools(mut self, source: Arc<dyn super::HostedChannelToolSource>) -> Self {
        self.channel_tools = Some(source);
        self
    }

    async fn known_state(&self, handle: &RuntimeHandle) -> crate::Result<RuntimeState> {
        self.states
            .lock()
            .await
            .get(handle)
            .cloned()
            .ok_or_else(|| AdapterError::Unavailable(format!("unknown runtime {}", handle.0)))
    }

    pub(crate) async fn open_desktop(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<crate::DesktopConnectionHandle> {
        self.backend.open_desktop(handle).await
    }
}

#[path = "adapter_sandbox.rs"]
mod sandbox;

#[path = "adapter_retained_policy.rs"]
mod retained_policy;

// Expand the provider permit methods before async_trait rewrites the hosted interfaces.
macro_rules! hosted_backend {
    ($($method:ident($request:ident) -> $response:ident as $variant:ident;)* {
        $($methods:tt)*
    }) => {
        /// Provider lifecycle and supervisor transport used by a hosted adapter.
        #[async_trait::async_trait]
        pub trait HostedBackend: Send + Sync {
            $(
                async fn $method(
                    &self,
                    handle: &RuntimeHandle,
                    request: &v4::$request,
                ) -> Result<v4::$response> {
                    match self.exchange_mutation(handle, &HostedMutation::$variant(request.clone())).await? {
                        HostedMutationReceipt::$variant(receipt) => Ok(receipt),
                        _ => Err(crate::AdapterError::unexpected_reply(stringify!($variant))),
                    }
                }
            )*
            async fn read_sandbox_owner_watermark(
                &self,
                _handle: &RuntimeHandle,
                _receiver: &$crate::wire::v4::RuntimeIdentity,
            ) -> $crate::Result<$crate::owner_protocol::SandboxOwnerWatermark> {
                Err($crate::AdapterError::Unsupported("Sandbox ownership watermark is unavailable".into()))
            }

            async fn challenge_sandbox_owner(
                &self,
                _handle: &RuntimeHandle,
                _owner: &$crate::owner_protocol::SandboxTransportOwner,
            ) -> Result<$crate::owner_protocol::SandboxOwnerChallenge> {
                Err($crate::AdapterError::Unsupported("Sandbox ownership exchange is unavailable".into()))
            }

            async fn confirm_sandbox_owner(
                &self,
                _handle: &RuntimeHandle,
                _confirmation: &$crate::owner_protocol::SandboxOwnerConfirmation,
            ) -> Result<$crate::owner_protocol::SandboxOwnerAcknowledgement> {
                Err($crate::AdapterError::Unsupported("Sandbox ownership exchange is unavailable".into()))
            }

            /// Observe one persisted runtime handle via a named provider GET without
            /// issuing any fleet inventory LIST.
            async fn observe_runtime(
                &self,
                _handle: &RuntimeHandle,
            ) -> Result<Option<RuntimeObservation>> {
                Err(crate::AdapterError::Unsupported(
                    "exact runtime observation is unavailable".into(),
                ))
            }

            /// Resolve the original provider for a fenced transition.
            fn transition_backend(&self, _handle: &RuntimeHandle) -> Result<&dyn HostedBackend> {
                Err(crate::AdapterError::Rejected(
                    "runtime has no provider transition authority".into(),
                ))
            }
            async fn prepare_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                operation_id: &str,
                action: crate::RuntimeTransitionAction,
            ) -> Result<crate::RuntimeTransitionPermit> {
                self.transition_backend(handle)?
                    .prepare_runtime_transition(handle, request, operation_id, action)
                    .await
            }
            async fn suspend_with_permit(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                self.transition_backend(handle)?
                    .suspend_with_permit(handle, request, permit)
                    .await
            }
            async fn resume_with_permit(
                &self,
                handle: &RuntimeHandle,
                previous: &ProviderSandboxRequest,
                next: &ProviderSandboxRequest,
                home: Option<&crate::HomeVolumeAttachment>,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                if let Some(home) = home {
                    self.verify_retained_home_route(handle, &home.request)?;
                }
                self.transition_backend(handle)?
                    .resume_with_permit(handle, previous, next, home, permit)
                    .await
            }
            async fn fence_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                self.transition_backend(handle)?
                    .fence_runtime_transition(handle, permit)
                    .await
            }
            $($methods)*
        }
    };
}

pub(super) use hosted_backend;

macro_rules! native_hosted_backend {
    ($($methods:tt)*) => {
        impl AgentSandboxBackend {
            async fn finish_resume(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
            ) -> Result<()> {
                if let Some(until) = request.funded_until {
                    self.client
                        .set_runtime_deadline(handle, request, until)
                        .await?;
                }
                self.bind_resumed(handle, request).await
            }
        }

        #[async_trait::async_trait]
        impl HostedBackend for AgentSandboxBackend {
            async fn observe_runtime(
                &self,
                handle: &RuntimeHandle,
            ) -> Result<Option<RuntimeObservation>> {
                let Some(object) = self.client.get(handle).await? else {
                    return Ok(None);
                };
                observation(&object).map(Some)
            }
            async fn prepare_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                operation_id: &str,
                action: RuntimeTransitionAction,
            ) -> Result<RuntimeTransitionPermit> {
                self.client
                    .prepare_transition(handle, request, operation_id, action)
                    .await
            }
            async fn suspend_with_permit(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                permit: &RuntimeTransitionPermit,
            ) -> Result<()> {
                self.client
                    .suspend_with_permit(handle, request, permit)
                    .await?;
                self.forget_assignment(handle);
                self.transport.retire(handle).await
            }
            async fn resume_with_permit(
                &self,
                handle: &RuntimeHandle,
                previous: &ProviderSandboxRequest,
                next: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                permit: &RuntimeTransitionPermit,
            ) -> Result<()> {
                self.client
                    .resume_with_permit(handle, previous, next, home, permit)
                    .await?;
                self.finish_resume(handle, next).await
            }
            async fn fence_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                permit: &RuntimeTransitionPermit,
            ) -> Result<()> {
                self.client.fence_transition(handle, permit).await
            }
            $($methods)*
        }
    };
}

pub(super) use native_hosted_backend;

macro_rules! routing_hosted_backend {
    ($($methods:tt)*) => {
        #[async_trait::async_trait]
        impl HostedBackend for RuntimeBackends {
            async fn observe_runtime(
                &self,
                handle: &RuntimeHandle,
            ) -> Result<Option<RuntimeObservation>> {
                self.for_handle(handle)?.observe_runtime(handle).await
            }

            fn transition_backend(&self, handle: &RuntimeHandle) -> Result<&dyn HostedBackend> {
                self.for_handle(handle)
            }

            async fn suspend(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
            ) -> Result<()> {
                self.for_handle(handle)?.suspend(handle, request).await
            }
            async fn verify_suspended(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                for_retirement: bool,
            ) -> Result<()> {
                self.for_handle(handle)?
                    .verify_suspended(handle, request, for_retirement)
                    .await
            }
            async fn resume(
                &self,
                handle: &RuntimeHandle,
                previous: &ProviderSandboxRequest,
                next: &ProviderSandboxRequest,
            ) -> Result<()> {
                self.for_handle(handle)?
                    .resume(handle, previous, next)
                    .await
            }
            async fn resume_with_home(
                &self,
                handle: &RuntimeHandle,
                previous: &ProviderSandboxRequest,
                next: &ProviderSandboxRequest,
                home: &HomeVolumeAttachment,
            ) -> Result<()> {
                self.for_handle(handle)?
                    .resume_with_home(handle, previous, next, home)
                    .await
            }
            $($methods)*
        }
    };
}

pub(super) use routing_hosted_backend;
