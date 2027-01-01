//! Explicit startup for the feature-enabled local qualification daemon.

use crate::{
    protocol::{startup_args, StartupArgs},
    transport::{validate_parent, ControlServer, Plan},
    Registry,
};
use layer2_core::agent_ownership::{OwnershipCoordinator, OwnershipStore};
use std::{future::Future, path::PathBuf, sync::Arc};

const USAGE: &str = "usage: cma --qualification-plan PLAN --qualification-control-socket SOCKET";

#[derive(Clone)]
pub struct Options {
    plan: Plan,
    socket: PathBuf,
}

pub fn startup_options(
    arguments: &[String],
    build: Option<&str>,
) -> Option<Result<Options, &'static str>> {
    let args: Vec<_> = arguments.iter().map(String::as_str).collect();
    match startup_args(&args) {
        StartupArgs::Other => None,
        StartupArgs::Usage => Some(Err(USAGE)),
        StartupArgs::Paths(plan, socket) => Some(parse(plan, socket, build)),
    }
}

fn parse(plan: &str, socket: &str, build: Option<&str>) -> Result<Options, &'static str> {
    let plan = PathBuf::from(plan);
    let socket = PathBuf::from(socket);
    if !plan.is_absolute() || !socket.is_absolute() {
        return Err(USAGE);
    }
    validate_parent(&socket).map_err(|_| "qualification socket directory refused")?;
    let build = build.ok_or("qualification build identity missing")?;
    let plan = Plan::open(&plan, build).map_err(|_| "qualification plan refused")?;
    Ok(Options { plan, socket })
}

impl Options {
    pub async fn bind<F>(
        self,
        registry: Registry,
        coordinator: Option<Arc<OwnershipCoordinator>>,
        prepare_renewal: impl FnOnce() -> F,
    ) -> Result<ControlServer, String>
    where
        F: Future<Output = Result<Arc<dyn OwnershipStore>, &'static str>>,
    {
        let renewal_store = if self.plan.needs_renewal_store() {
            let coordinator = coordinator
                .as_ref()
                .ok_or("qualification renewal requires Agent ownership")?;
            let isolated = prepare_renewal().await?;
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
