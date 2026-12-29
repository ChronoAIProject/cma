//! Connection store composition.

use std::sync::Arc;

use cma_connections::{ConnectionSandboxStore, StoredConnectionTargets};
use layer2_core::{sandbox::agent_access::AgentAccessError, ServiceId, SubjectId};

use crate::store::{MongoSandboxStore, MongoStores};

#[async_trait::async_trait]
impl ConnectionSandboxStore for MongoSandboxStore {
    async fn access_request_connection_services(
        &self,
        owner: &SubjectId,
        id: &str,
    ) -> Result<Vec<ServiceId>, AgentAccessError> {
        self.access_request_connection_services(owner, id).await
    }
}

pub(crate) fn stored_targets(
    stores: &MongoStores,
    policy: Arc<dyn layer2_core::sandbox::SandboxPolicySource>,
) -> Arc<StoredConnectionTargets> {
    Arc::new(StoredConnectionTargets {
        sandbox_model: stores.sandbox_model.clone(),
        sandbox_profiles: stores.sandbox_profiles.clone(),
        trigger_definitions: stores.trigger_definitions.clone(),
        policy,
    })
}

#[cfg(test)]
mod browser_repository_access_tests;
#[cfg(test)]
mod targets_scope_tests;
