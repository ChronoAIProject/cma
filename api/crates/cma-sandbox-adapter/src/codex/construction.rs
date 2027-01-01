//! Configure the hosted Codex adapter and its runtime services.

#[doc(hidden)]
#[macro_export]
macro_rules! codex_hosted_construction {
    () => {
use super::*;

/// Configuration for Codex inside a hosted sandbox.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodexSandboxSpec {
    pub deployment: HostedDeployment,
    pub config: CodexConfig,
}

/// Complete Codex sandbox adapter.
pub struct CodexAdapter {
    pub(super) hosted: HostedAdapter,
}

impl CodexAdapter {
    pub fn new(backend: Arc<dyn HostedBackend>, spec: CodexSandboxSpec) -> Self {
        let runtime = Arc::new(CodexRuntime::new(spec.config));
        Self {
            hosted: HostedAdapter::new(backend, runtime, spec.deployment),
        }
    }

    pub fn with_backend<B>(backend: B, spec: CodexSandboxSpec) -> Self
    where
        B: HostedBackend + 'static,
    {
        Self::new(Arc::new(backend), spec)
    }

    /// Build the adapter and retain an inspectable hosted test double.
    pub fn in_memory(spec: CodexSandboxSpec) -> (Self, InMemoryHostedBackend) {
        let backend = InMemoryHostedBackend::default();
        (Self::with_backend(backend.clone(), spec), backend)
    }

    pub fn hosted(&self) -> &HostedAdapter {
        &self.hosted
    }

    pub fn with_native_runtime_image(mut self, image: crate::RuntimeImage) -> crate::Result<Self> {
        self.hosted = self.hosted.with_native_runtime_image(image)?;
        Ok(self)
    }

    pub fn with_home_volumes(mut self, store: Arc<dyn crate::HomeVolumeStore>) -> Self {
        self.hosted = self.hosted.with_home_volumes(store);
        self
    }

    pub fn with_provider_tools(
        mut self,
        source: std::sync::Arc<dyn crate::hosted::HostedProviderToolSource>,
    ) -> Self {
        self.hosted = self.hosted.with_provider_tools(source);
        self
    }

    pub fn with_access_tools(
        mut self,
        source: Arc<dyn crate::hosted::HostedAccessToolSource>,
    ) -> Self {
        self.hosted = self.hosted.with_access_tools(source);
        self
    }

    pub fn with_channel_tools(
        mut self,
        source: Arc<dyn crate::hosted::HostedChannelToolSource>,
    ) -> Self {
        self.hosted = self.hosted.with_channel_tools(source);
        self
    }
}

impl HostedAgentRuntime for CodexRuntime {
    fn home_plan(&self, request: &AgentHomeRequest) -> crate::Result<AgentHomePlan> {
        self.render_home(request).map_err(Into::into)
    }

    fn launch(&self, request: &AgentOpenRequest) -> crate::Result<AgentLaunch> {
        self.render_process(request).map_err(Into::into)
    }

    fn open_settings(&self, request: &AgentOpenRequest) -> crate::Result<HostedAgentOpenSettings> {
        use cma_sandbox_adapter::{
            codex_hosted_runtime::codex_already_initialized_error,
            codex_hosted_runtime_policy::codex_hosted_open,
        };

        let (permission_mode, own_credential) =
            codex_hosted_open(request.options.permission, request.options.own_credential);
        Ok(HostedAgentOpenSettings {
            coordinated_ingress: false,
            retained_json: false,
            bounded_raw_output: false,
            bounded_permission_state: false,
            output_json_budget: false,
            shared_runtime_output: false,
            // Only the exact established bridge error permits reattachment.
            already_initialized_error: Some(codex_already_initialized_error()),
            open_completion: Some(crate::hosted::HostedOpenCompletionProtocol::V1),
            context_refresh: None,
            permission_mode: Some(permission_mode.into()),
            retained_permission: None,
            own_credential,
            channel_tool: None,
            provider_tool: None,
            access_tool: None,
            recovered_prompt: None,
            recovered_context_sequence: None,
        })
    }
}
    };
}
