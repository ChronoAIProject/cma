//! Retained command execution remains composed independently of fresh ingress.
use std::sync::Arc;

use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::{
    resource_access::ResourceAccessService,
    sandbox::{
        agent_io::{AgentCommandAuthorizer, CommandSourceGuard},
        AgentContextService,
    },
};

use crate::{AgentOperationService, ResourceCommandExecution};

/// Dependencies supplied by the application before enabling command pickup.
/// Keep the concrete store type until the scheduler has borrowed its own handle.
pub struct ProductionCommandDependencies<Store> {
    pub source_guard: Option<Arc<dyn CommandSourceGuard>>,
    pub authority: Arc<dyn AgentCommandAuthorizer>,
    pub access: Arc<ResourceAccessService>,
    pub store: Arc<Store>,
    pub operations: Arc<AgentOperationService>,
    pub context: Arc<AgentContextService>,
}

impl<Store: AgentCommandStore + 'static> ProductionCommandDependencies<Store> {
    /// Every production worker can drain and reconcile accepted controls. Stage
    /// and platform gates apply only when a held control is released.
    // formal: no decision — Transfer each dependency unchanged and erase only the store implementation type.
    pub fn execution(self) -> ResourceCommandExecution {
        ResourceCommandExecution {
            source_guard: self.source_guard,
            authority: self.authority,
            access: self.access,
            store: self.store,
            operations: self.operations,
            context: self.context,
        }
    }
}
