use super::*;
use cma_sandbox_ops::lifecycle_authority_rules as lifecycle_rules;
use cma_sandbox_ops::lifecycle_provision_rules::{
    lifecycle_desktop_image, lifecycle_pool, lifecycle_ready_agent, DesktopImageChoice,
    LifecyclePool,
};
use layer2_core::sandbox::desktop_creation::{DesktopAvailability, DesktopCapability};

pub(super) fn agent_status_ready(status: layer2_core::sandbox::AgentStatus) -> bool {
    use layer2_core::sandbox::AgentStatus;
    lifecycle_ready_agent(status.is_live(), status == AgentStatus::Starting)
}

impl InlineAgentLifecycle {
    pub(super) async fn selected_pool(
        &self,
        request: &AgentLifecycleCreateRequest,
    ) -> Result<
        Option<crate::store::warm_pools_v2::selection::SelectedPool>,
        AgentLifecycleProvisioningError,
    > {
        use layer2_core::warm_pool::WarmPoolLane;
        let lane = match lifecycle_pool(
            request.workspace_id.is_some() || request.sandbox_id.is_some(),
            request.machine_included,
        ) {
            LifecyclePool::Existing => return Ok(None),
            LifecyclePool::Agent => WarmPoolLane::Agent,
            LifecyclePool::Machine => WarmPoolLane::Machine,
        };
        crate::store::warm_pools_v2::selection::read(&self.operations.database(), lane)
            .await
            .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
    }

    pub(super) async fn read_desktop_capability(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        scope: layer1_public::rest::DesktopCreationScope,
    ) -> Result<DesktopCapability, AgentLifecycleProvisioningError> {
        self.authority(caller, context)?;
        if !lifecycle_rules::lifecycle_creation_granted(
            caller.authorization.allows(Capability::UseOwnSandboxes),
            caller.authorization.allows(Capability::CreateSandbox),
            scope.workspace_id.is_some(),
            scope.sandbox_id.is_some(),
        ) {
            return Err(AgentLifecycleProvisioningError::Forbidden);
        }
        let request = AgentLifecycleCreateRequest {
            name: "Desktop capability".into(),
            title_mode: None,
            initial_message: None,
            template: None,
            desktop: true,
            machine_included: false,
            workspace_id: scope.workspace_id,
            sandbox_id: scope.sandbox_id,
            image: None,
            repository: None,
            profile: None,
        };
        validate_request(&request)?;
        let selected = self.selected_pool(&request).await?;
        self.inspect_desktop(
            caller,
            context,
            &request,
            selected.as_ref().map(|p| p.image.as_str()),
            selected.as_ref().map_or(self.capacity, |p| p.capacity),
        )
        .await
    }

    pub(super) async fn resolve_desktop_image(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        request: &AgentLifecycleCreateRequest,
        resolved_image: Option<String>,
        capacity: layer3_adapter::SandboxCapacity,
    ) -> Result<Option<String>, AgentLifecycleProvisioningError> {
        if !request.desktop {
            return Ok(resolved_image);
        }
        let capability = self
            .inspect_desktop(
                caller,
                context,
                request,
                resolved_image.as_deref(),
                capacity,
            )
            .await?;
        match lifecycle_desktop_image(
            capability.available(),
            capability.state == DesktopAvailability::TemporarilyUnavailable,
            request.workspace_id.is_some() || request.sandbox_id.is_some(),
        ) {
            DesktopImageChoice::Unavailable => Err(AgentLifecycleProvisioningError::Unavailable),
            DesktopImageChoice::Unsupported => Err(
                AgentLifecycleProvisioningError::DesktopUnsupported(capability.reason),
            ),
            DesktopImageChoice::CapabilityImage => Ok(capability.runtime_image),
            DesktopImageChoice::RetainedImage => Ok(resolved_image),
        }
    }

    pub(super) async fn inspect_desktop(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        request: &AgentLifecycleCreateRequest,
        image: Option<&str>,
        capacity: layer3_adapter::SandboxCapacity,
    ) -> Result<DesktopCapability, AgentLifecycleProvisioningError> {
        let parent = if request.workspace_id.is_some() {
            Some(
                self.contextual_workspace(caller, context.map(|value| &value.actor), request)
                    .await?
                    .1,
            )
        } else if request.sandbox_id.is_some() {
            Some(
                self.contextual_sandbox(caller, context.map(|value| &value.actor), request)
                    .await?,
            )
        } else {
            None
        };
        match &self.desktop {
            Some(service) => Ok(service.capability(image, capacity, parent.as_ref()).await),
            None => Ok(DesktopCapability::unavailable(
                "This deployment has no verified desktop runtime.",
            )),
        }
    }

    pub(super) async fn wait_for_prepared_agent(
        &self,
        caller: &Caller,
        agent: &AgentId,
        lease: &LifecycleLease,
        desktop: bool,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        self.wait_for_prepared_agent_status(caller, agent, lease, desktop, false)
            .await
    }

    pub(super) async fn wait_for_prepared_agent_status(
        &self,
        caller: &Caller,
        agent: &AgentId,
        lease: &LifecycleLease,
        desktop: bool,
        already_ready: bool,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        if already_ready {
            if desktop {
                self.progress_pair(
                    lease,
                    (
                        "desktop_preparation",
                        "running",
                        "Preparing the Agent desktop; the first task is retained",
                    ),
                    (
                        "desktop_preparation",
                        "ready",
                        "Desktop prepared; Live requires an observed frame",
                    ),
                )
                .await?;
            }
            return Ok(());
        }
        if desktop {
            self.progress(
                lease,
                "desktop_preparation",
                "running",
                "Preparing the Agent desktop; the first task is retained",
            )
            .await?;
        }
        self.wait_for_agent_ready(caller, agent).await?;
        if desktop {
            self.progress(
                lease,
                "desktop_preparation",
                "ready",
                "Desktop prepared; Live requires an observed frame",
            )
            .await?;
        }
        Ok(())
    }
}
