use std::collections::BTreeMap;
use std::path::Path;

use layer3_adapter::wire::v4::AgentProcessPlan;
use layer3_adapter::AgentLaunch;

use super::{Supervisor, MAX_AGENT_SLOTS};
use crate::failure::{Result, RuntimeError};
use crate::mutation_store::ProcessFilter;
use crate::paths::{path_is_directory, safe_component};

#[path = "supervisor_agent_receipts.rs"]
pub(super) mod receipts;
#[cfg(all(test, target_os = "linux"))]
#[path = "supervisor_agent_resources_tests.rs"]
mod resources_tests;
#[path = "supervisor_slot_v4.rs"]
pub(super) mod slot_v4;

impl Supervisor {
    pub(super) async fn validate_launch(&self, launch: &AgentLaunch) -> Result<()> {
        safe_component(launch.agent_id.as_str(), "agent id")?;
        let agents = self.agents.read().await;
        if agents.contains_key(&launch.agent_id) {
            return Err(RuntimeError::rejected(
                "agent_already_open",
                "agent slot already has a process",
            ));
        }
        if agents.len() >= MAX_AGENT_SLOTS {
            return Err(RuntimeError::rejected(
                "agent_capacity_reached",
                format!("runtime already has its maximum {MAX_AGENT_SLOTS} agent slots"),
            ));
        }
        drop(agents);
        let expected_home = self.config.agent_home(launch.agent_id.as_str());
        if Path::new(&launch.home) != expected_home || !path_is_directory(&expected_home) {
            return Err(RuntimeError::rejected(
                "agent_home_invalid",
                "agent launch does not name its materialized home",
            ));
        }
        let cwd = Path::new(&launch.cwd);
        if crate::worktree::parse_path(&self.config.home, cwd).is_none()
            || !path_is_directory(cwd)
            || !cwd.join(".git").is_file()
        {
            return Err(RuntimeError::rejected(
                "agent_worktree_invalid",
                "agent launch cwd is not a prepared worktree",
            ));
        }
        if self
            .agents
            .read()
            .await
            .values()
            .any(|agent| agent.launch.cwd == launch.cwd)
        {
            return Err(RuntimeError::rejected(
                "worktree_agent_exists",
                "worktree already has an agent process",
            ));
        }
        if self
            .mutations
            .active(ProcessFilter::Agent(launch.agent_id.as_str().into()))
            .await?
        {
            return Err(RuntimeError::rejected(
                "agent_already_open",
                "agent slot has a durable open without a completed close",
            ));
        }
        if self
            .mutations
            .active(ProcessFilter::Worktree(launch.cwd.clone()))
            .await?
        {
            return Err(RuntimeError::rejected(
                "worktree_agent_exists",
                "worktree already has a durable agent open",
            ));
        }
        validate_program(&launch.program, &launch.args)
    }

    pub(crate) fn validate_slot_launch_plan(&self, plan: &AgentProcessPlan) -> Result<()> {
        validate_program(&plan.program, &plan.args)?;
        self.process_environment(&plan.env).map(drop)
    }

    pub(super) fn launch_environment(
        &self,
        launch: &AgentLaunch,
    ) -> Result<BTreeMap<String, String>> {
        let mut environment = self.process_environment(&launch.env)?;
        environment.insert("HOME".into(), launch.home.clone());
        environment.insert(
            "CMA_BROWSER_SOCKET".into(),
            crate::browser::directory(&self.config, &self.boot_id, launch.agent_id.as_str())
                .join("browser.sock")
                .to_string_lossy()
                .into_owned(),
        );
        Ok(environment)
    }

    fn process_environment(
        &self,
        overrides: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>> {
        let mut environment = self.config.process_env.clone();
        for (name, value) in overrides {
            super::validate_environment(name, value)?;
            if (super::reserved(name)
                || (self.config.github_proxy.is_some()
                    && crate::github_proxy::reserved_environment(name)))
                && environment.get(name) != Some(value)
            {
                return Err(RuntimeError::rejected(
                    "agent_environment_conflict",
                    format!("agent environment cannot override reserved variable {name}"),
                ));
            }
            environment.insert(name.clone(), value.clone());
        }
        Ok(environment)
    }
}

fn validate_program(program: &str, args: &[String]) -> Result<()> {
    if program.is_empty()
        || program.contains('\0')
        || args.iter().any(|argument| argument.contains('\0'))
    {
        return Err(RuntimeError::rejected(
            "agent_program_invalid",
            "agent program or argument contains an invalid value",
        ));
    }
    Ok(())
}
