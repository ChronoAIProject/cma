use std::sync::Arc;

use crate::agent_lifecycle::ImageResolver;
use async_trait::async_trait;
use cma_trigger::{
    inline_image::InlineImageResolver, inline_image_rules::InlineImageFailure,
    inline_materializer::InlineTriggerMaterializer, machine_capacity::InlineMachineCapacitySource,
    machine_capacity_rules::MachinePoolObservation,
};
use layer1_public::rest::{AgentLifecycleImageReference, AgentLifecycleProvisioningError};
use layer2_core::profiles::{PrivateProfileCreationService, ProfileCapacityBounds};

pub(crate) fn inline_trigger_materializer(
    profile_store: Arc<dyn layer2_core::bots::BotProfileStore>,
    bounds: ProfileCapacityBounds,
    capacity: layer3_adapter::SandboxCapacity,
    scanner: Arc<dyn layer2_core::profiles::PublicValueScanner>,
    image_resolver: Arc<dyn ImageResolver>,
) -> Arc<InlineTriggerMaterializer> {
    InlineTriggerMaterializer::new(
        PrivateProfileCreationService::new(profile_store, bounds, scanner),
        capacity,
        Arc::new(TriggerImageResolver(image_resolver)),
    )
}

pub(crate) struct InlineMachineSource {
    pub database: mongodb::Database,
    pub released: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
}

#[async_trait]
impl InlineMachineCapacitySource for InlineMachineSource {
    type Capacity = layer3_adapter::SandboxCapacity;

    async fn selected_pool(&self) -> MachinePoolObservation<Self::Capacity> {
        use layer2_core::warm_pool::WarmPoolLane;
        match crate::store::warm_pools_v2::selection::read(&self.database, WarmPoolLane::Machine)
            .await
        {
            Ok(Some(pool)) => MachinePoolObservation::Selected {
                immutable: crate::agent_lifecycle::valid_immutable_image(&pool.image),
                capacity: pool.capacity,
            },
            Ok(None) => MachinePoolObservation::Absent,
            Err(_) => MachinePoolObservation::LookupFailed,
        }
    }

    fn released_machine_image_is_immutable(&self) -> Option<bool> {
        self.released
            .snapshot()
            .machine
            .as_deref()
            .map(crate::agent_lifecycle::valid_immutable_image)
    }
}

struct TriggerImageResolver(Arc<dyn ImageResolver>);

#[async_trait]
impl InlineImageResolver for TriggerImageResolver {
    fn retirement_enabled(&self) -> bool {
        self.0.retirement_enabled()
    }

    async fn resolve(
        &self,
        delegated_credential: Option<&str>,
        id: &str,
        version: Option<&str>,
    ) -> Result<String, InlineImageFailure> {
        self.0
            .resolve(delegated_credential, &image_reference(id, version))
            .await
            .map_err(image_resolution_failure)
    }

    async fn resolve_retained(
        &self,
        delegated_credential: Option<&str>,
        id: &str,
        version: Option<&str>,
        retained_reference: &str,
    ) -> Result<String, InlineImageFailure> {
        self.0
            .resolve_retained(
                delegated_credential,
                &image_reference(id, version),
                retained_reference,
            )
            .await
            .map_err(image_resolution_failure)
    }
}

fn image_reference(id: &str, version: Option<&str>) -> AgentLifecycleImageReference {
    AgentLifecycleImageReference {
        id: id.to_owned(),
        version: version.map(str::to_owned),
    }
}

fn image_resolution_failure(error: AgentLifecycleProvisioningError) -> InlineImageFailure {
    match error {
        AgentLifecycleProvisioningError::Forbidden => InlineImageFailure::Forbidden,
        AgentLifecycleProvisioningError::ImageAccessDenied => InlineImageFailure::AccessDenied,
        AgentLifecycleProvisioningError::SignInRequired => InlineImageFailure::SignInRequired,
        AgentLifecycleProvisioningError::ImageSelectionUnsupported => {
            InlineImageFailure::SelectionUnsupported
        }
        _ => InlineImageFailure::Unavailable,
    }
}

#[cfg(test)]
#[path = "inline_tests.rs"]
mod tests;
