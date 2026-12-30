//! Explicit startup for the feature-enabled local qualification daemon.

use cma_qualification::{
    transport::{ControlServer, Plan},
    Registry,
};
use layer2_core::agent_ownership::OwnershipCoordinator;
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(crate) struct Options {
    plan: Plan,
    socket: PathBuf,
}

pub(crate) fn startup_options(arguments: &[String]) -> Option<Result<Options, &'static str>> {
    crate::warm_pools_v2::qual_ctl::relay_if_requested(arguments);
    cma_qualification::transport::startup_options(arguments, option_env!("CHRONO_BUILD_SHA"))
        .map(|result| result.map(|(plan, socket)| Options { plan, socket }))
}

impl Options {
    pub(crate) async fn bind(
        self,
        registry: Registry,
        coordinator: Option<Arc<OwnershipCoordinator>>,
        config: &crate::config::Config,
    ) -> Result<ControlServer, String> {
        let renewal_store = if self.plan.needs_renewal_store() {
            let coordinator = coordinator
                .as_ref()
                .ok_or("qualification renewal requires Agent ownership")?;
            let isolated =
                crate::store::agent_ownership::MongoAgentOwnership::prepare_qualification_renewal(
                    &config.mongodb_uri,
                    &config.mongodb_database,
                )
                .await?;
            if !coordinator.attach_qualification_renewal(Arc::new(registry.clone())) {
                return Err("qualification renewal hook already installed".into());
            }
            Some(isolated)
        } else {
            None
        };
        ControlServer::bind(self.socket, self.plan, registry, coordinator, renewal_store)
            .map_err(|_| "qualification control socket refused".into())
    }
}
