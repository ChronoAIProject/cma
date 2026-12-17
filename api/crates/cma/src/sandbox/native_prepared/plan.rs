use layer2_core::profiles::{
    AgentProvider, EnvironmentVariable, ModelAccess, SandboxProfileContent, WorkspaceLocation,
    WorkspaceProfileContent,
};
use layer2_core::{warm_pool::WarmPoolLane, ServiceId};
use layer3_adapter::HomeVolumePolicy;

use crate::{config::Config, store::native_prepared::NativePreparedPlan};

pub(crate) struct PreparedPlans {
    agent: Option<NativePreparedPlan>,
    machine: Option<NativePreparedPlan>,
}

impl PreparedPlans {
    #[cfg(test)]
    pub(crate) fn agent_fixture(plan: NativePreparedPlan) -> Self {
        Self {
            agent: Some(plan),
            machine: None,
        }
    }

    pub(crate) fn new(config: &Config, home_policy: &HomeVolumePolicy) -> Result<Self, String> {
        let agent = lane_plan(
            config,
            home_policy,
            config.runtime.native_prepared_target,
            &config.runtime.sandbox_image,
            false,
        )?;
        let machine = match &config.runtime.machine_sandbox_image {
            Some(image) => lane_plan(
                config,
                home_policy,
                config.runtime.native_machine_prepared_target,
                image,
                true,
            )?,
            None if config.runtime.native_machine_prepared_target == 0 => None,
            None => return Err("prepared Machine image missing".into()),
        };
        Ok(Self { agent, machine })
    }

    pub(crate) fn for_release(
        &self,
        lane: WarmPoolLane,
        image: &str,
        capacity: layer3_adapter::SandboxCapacity,
    ) -> Result<Option<NativePreparedPlan>, String> {
        let plan = match lane {
            WarmPoolLane::Agent => &self.agent,
            WarmPoolLane::Machine => &self.machine,
        };
        plan.as_ref()
            .map(|plan| {
                plan.for_runtime(image, capacity)
                    .map_err(|error| error.to_string())
            })
            .transpose()
    }
}

fn lane_plan(
    config: &Config,
    home_policy: &HomeVolumePolicy,
    target: u8,
    image: &str,
    machine: bool,
) -> Result<Option<NativePreparedPlan>, String> {
    if target == 0 {
        return Ok(None);
    }
    let services: Vec<_> = crate::config::REQUIRED_BASELINE_SERVICES
        .iter()
        .map(|id| ServiceId::new(*id))
        .collect();
    let mut reaches = config.baseline_services.clone();
    reaches.extend(services.clone());
    let environment_variables = if machine {
        vec![EnvironmentVariable {
            name: "CMA_MACHINE_INCLUDED".into(),
            value: "1".into(),
        }]
    } else {
        Vec::new()
    };
    NativePreparedPlan::new(
        SandboxProfileContent {
            runtime_image: machine.then(|| image.to_owned()),
            cpu_millis: config.agent_manager_sandbox_capacity.cpu_millis,
            memory_mib: config.agent_manager_sandbox_capacity.memory_mib,
            service_scopes: services,
            agent_provider: AgentProvider::Codex,
            model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 16,
            max_agents_per_workspace: 16,
            workspace_profiles: Vec::new(),
            software_install_commands: Vec::new(),
            environment_variables,
        },
        WorkspaceProfileContent {
            name: "workspace".into(),
            location: WorkspaceLocation::Directory {
                name: "workspace".into(),
            },
            setup_commands: Vec::new(),
            agent_profiles: Vec::new(),
        },
        crate::agent_lifecycle::prepared_default_agent_profile_for(&config.features)?,
        reaches,
        image.to_owned(),
        config.execution,
        home_policy.clone(),
    )
    .map(Some)
    .map_err(|error| error.to_string())
}
