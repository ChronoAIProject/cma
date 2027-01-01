use super::*;
use cma_sandbox_ops::desktop_prepared_driver::prepare_desktop_agent;
use cma_sandbox_ops::desktop_prepared_rules::{
    desktop_agent_ready, desktop_image_admission, desktop_parent, desktop_pool,
    desktop_probe_image, DesktopImageAdmission, DesktopProbe,
};
use cma_sandbox_ops::lifecycle_authority_rules as lifecycle_rules;
use cma_sandbox_ops::lifecycle_authority_rules::ContextualParent;
use cma_sandbox_ops::lifecycle_provision_rules::{DesktopImageChoice, LifecyclePool};
use layer2_core::sandbox::desktop_creation::{DesktopAvailability, DesktopCapability};

// formal: core — Delegate to exact completed Agent readiness with original Domain liveness. | desktop_prepared_rules::desktop_agent_ready
pub(super) fn agent_status_ready(status: layer2_core::sandbox::AgentStatus) -> bool {
    desktop_agent_ready(status)
}

impl InlineAgentLifecycle {
    // formal: blocked — Read the original lane only after selecting it from the complete request. | MongoDB | desktop_pool | lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
    pub(super) async fn selected_pool(
        &self,
        request: &AgentLifecycleCreateRequest,
    ) -> Result<
        Option<crate::store::warm_pools_v2::selection::SelectedPool>,
        AgentLifecycleProvisioningError,
    > {
        use layer2_core::warm_pool::WarmPoolLane;
        let lane = match desktop_pool(
            request.workspace_id.as_deref(),
            request.sandbox_id.as_deref(),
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

    // formal: blocked — Bind original caller, authorized parent and warm-pool read to Desktop observation. | Agent and Sandbox services | lifecycle_creation_granted, desktop_pool, desktop_parent | lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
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

    // formal: blocked — Observe Desktop capability only for a Desktop request, then preserve the exact image route and original evidence. | Desktop service | desktop_image_admission, desktop_probe_image | lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
    pub(super) async fn resolve_desktop_image(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        request: &AgentLifecycleCreateRequest,
        resolved_image: Option<String>,
        capacity: layer3_adapter::SandboxCapacity,
    ) -> Result<Option<String>, AgentLifecycleProvisioningError> {
        let resolved_image = match desktop_image_admission(request.desktop, resolved_image) {
            DesktopImageAdmission::Keep(image) => return Ok(image),
            DesktopImageAdmission::Inspect(image) => image,
        };
        let capability = self
            .inspect_desktop(
                caller,
                context,
                request,
                resolved_image.as_deref(),
                capacity,
            )
            .await?;
        let probe = match capability.state {
            DesktopAvailability::Available => DesktopProbe::Available,
            DesktopAvailability::Unsupported => DesktopProbe::Unsupported,
            DesktopAvailability::TemporarilyUnavailable => DesktopProbe::TemporarilyUnavailable,
        };
        match desktop_probe_image(
            probe,
            request.workspace_id.as_deref(),
            request.sandbox_id.as_deref(),
        ) {
            DesktopImageChoice::Unavailable => Err(AgentLifecycleProvisioningError::Unavailable),
            DesktopImageChoice::Unsupported => Err(
                AgentLifecycleProvisioningError::DesktopUnsupported(capability.reason),
            ),
            DesktopImageChoice::CapabilityImage => Ok(capability.runtime_image),
            DesktopImageChoice::RetainedImage => Ok(resolved_image),
        }
    }

    // formal: blocked — Authorize the exact selected parent before observing Desktop capability. | authenticated parent and Desktop service | desktop_parent | lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
    pub(super) async fn inspect_desktop(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        request: &AgentLifecycleCreateRequest,
        image: Option<&str>,
        capacity: layer3_adapter::SandboxCapacity,
    ) -> Result<DesktopCapability, AgentLifecycleProvisioningError> {
        let actor = context.map(|value| &value.actor);
        let parent = match desktop_parent(
            request.workspace_id.as_deref(),
            request.sandbox_id.as_deref(),
        ) {
            ContextualParent::Workspace(_) => {
                Some(self.contextual_workspace(caller, actor, request).await?.1)
            }
            ContextualParent::Sandbox(_) => {
                Some(self.contextual_sandbox(caller, actor, request).await?)
            }
            ContextualParent::NoParent => None,
            ContextualParent::Forbidden => return Err(AgentLifecycleProvisioningError::Forbidden),
        };
        match &self.desktop {
            Some(service) => Ok(service.capability(image, capacity, parent.as_ref()).await),
            None => Ok(DesktopCapability::unavailable(
                "This deployment has no verified desktop runtime.",
            )),
        }
    }

    // formal: core — Use the original Agent, lease and Desktop flag for an unfinished preparation. | desktop_prepared_driver::prepare_desktop_agent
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

    // formal: blocked — Bind the original Agent and lease to the preparation writer and ready wait. | MongoDB and Agent service | prepare_desktop_agent | lifecycle_readiness::desktop_preparation_keeps_the_original_effects
    pub(super) async fn wait_for_prepared_agent_status(
        &self,
        caller: &Caller,
        agent: &AgentId,
        lease: &LifecycleLease,
        desktop: bool,
        already_ready: bool,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        prepare_desktop_agent(
            already_ready,
            desktop,
            |first, second| self.progress_pair(lease, first, second),
            |(phase, status, message)| self.progress(lease, phase, status, message),
            || self.wait_for_agent_ready(caller, agent),
        )
        .await
    }
}
