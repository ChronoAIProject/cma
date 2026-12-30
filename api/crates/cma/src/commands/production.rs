//! Retained command execution remains composed independently of fresh ingress.
use std::sync::Arc;

use layer2_core::{
    resource_access::ResourceAccessService,
    sandbox::{agent_io::AgentCommandAuthorizer, AgentContextService, AgentOperationService},
};

use cma_conversation_service::ResourceCommandExecution;

pub(crate) struct ProductionCommandDependencies {
    pub source_guard: Option<Arc<dyn layer2_core::sandbox::agent_io::CommandSourceGuard>>,
    pub authority: Arc<dyn AgentCommandAuthorizer>,
    pub access: Arc<ResourceAccessService>,
    pub store: Arc<crate::store::MongoSandboxStore>,
    pub operations: Arc<AgentOperationService>,
    pub context: Arc<AgentContextService>,
}

impl ProductionCommandDependencies {
    /// Every production worker can drain and reconcile accepted controls. Stage
    /// and platform gates apply only when a held control is released.
    pub(crate) fn execution(self) -> Arc<ResourceCommandExecution> {
        Arc::new(ResourceCommandExecution {
            source_guard: self.source_guard,
            authority: self.authority,
            access: self.access,
            store: self.store,
            operations: self.operations,
            context: self.context,
        })
    }
}
