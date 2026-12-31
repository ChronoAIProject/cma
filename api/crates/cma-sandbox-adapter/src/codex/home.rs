use std::collections::BTreeSet;

use cma_sandbox_contract::provider_selection::{
    HOME_ENVIRONMENT_NAME, MANAGED_PROXY_ENVIRONMENT_NAME, NYXID_SKILL_ID, ORNN_MANUAL_SKILL_ID,
};

use super::home_identity::{codex_home_component, codex_worktree_shape};
use super::{
    config::{render_config, CodexConfig},
    home_plan::{
        codex_fallback_link, codex_launch_plan, codex_skill_claim, codex_skill_name,
        CodexLaunchPlan,
    },
};
use cma_runtime_wire::{
    agent::{
        AgentHomePlan, AgentHomeRequest, AgentLaunch, AgentOpenRequest, AgentSlot, HomeFile,
        HomeSymlink, RuntimeOptions,
    },
    runtime_failure::WireValueError,
};

type Result<T> = std::result::Result<T, WireValueError>;
pub const PLACEHOLDER_CREDENTIAL: &str = "local-proxy-no-credential-needed";

pub const BRIDGE_PROGRAM: &str = "codex-acp";
pub const SHARED_AUTH_PATH: &str = "/home/cma/.cma/provider/codex/auth.json";
pub const AGENT_HOME_ROOT: &str = "/home/cma/.cma/agents";
const BASELINE_SKILLS: [(&str, &str); 2] = [
    (NYXID_SKILL_ID, "/home/cma/.codex/skills/nyxid"),
    (
        ORNN_MANUAL_SKILL_ID,
        "/home/cma/.codex/skills/ornn-agent-manual-cli",
    ),
];

// formal: core — Render the original Agent slot under the fixed provider Home root. | codex::prepared_paths::prepared_agent_home
pub fn expected_home(slot: &AgentSlot) -> String {
    super::prepared_paths::prepared_agent_home(AGENT_HOME_ROOT, &slot.0)
}

// formal: core — Keep only qualified slot identities in the ordered, deduplicated exclusion paths. | codex::home_identity::codex_home_component
pub fn checkpoint_exclusions(agents: &[AgentSlot]) -> Result<Vec<String>> {
    // Preserve the wire paths across runtime upgrades so admitted holds replay
    // exactly. New runtimes expand these generated roots during archive capture.
    let mut paths = BTreeSet::from([".codex/tmp/arg0".to_string()]);
    for agent in agents {
        validate_slot(agent)?;
        // The 0.147 root identifies the provider-owned executable alias directory.
        paths.insert(format!(".cma/agents/{}/home/tmp/arg0", agent.0));
    }
    Ok(paths.into_iter().collect())
}

/// Render files, links, and requested archives for one Codex home.
// formal: core — Bind the exact Home and skills before rendering the original projection. | codex::home_plan::codex_skill_claim
pub fn render_agent_home(
    request: &AgentHomeRequest,
    config: &CodexConfig,
) -> Result<AgentHomePlan> {
    validate_slot(&request.options.slot)?;
    if !super::prepared_paths::codex_home_binding(
        AGENT_HOME_ROOT,
        &request.options.slot.0,
        &request.options.home_directory,
    ) {
        return Err(WireValueError::Rejected(
            "Codex home does not match its agent slot".into(),
        ));
    }

    let mut ids: BTreeSet<&str> = BTreeSet::new();
    let mut names: BTreeSet<&str> = BTreeSet::new();
    for skill in &request.skills {
        if !codex_home_component(skill.id.as_bytes())
            || !ids.insert(&skill.id)
            || !codex_skill_claim(skill.archive_sha256.as_bytes(), &skill.source_url)
            || skill.name.as_deref().is_some_and(|name| {
                !codex_skill_name(name) || !names.insert(name)
            })
        {
            return Err(WireValueError::Rejected(format!(
                "invalid or duplicate agent skill {}",
                skill.id
            )));
        }
    }

    let plan = credential_plan(&request.options)?;
    let mut symlinks = match plan {
        CodexLaunchPlan::IsolatedManaged => Vec::new(),
        CodexLaunchPlan::SharedManaged | CodexLaunchPlan::SharedCredential => vec![HomeSymlink {
            path: "auth.json".into(),
            target: SHARED_AUTH_PATH.into(),
        }],
    };
    symlinks.extend(
        BASELINE_SKILLS
            .iter()
            .filter(|(id, _)| codex_fallback_link(ids.contains(id), names.contains(id)))
            .map(|(id, target)| HomeSymlink {
                path: format!("skills/{id}"),
                target: (*target).to_string(),
            }),
    );

    Ok(AgentHomePlan {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        agent_id: request.options.slot.clone(),
        files: vec![
            HomeFile {
                path: "config.toml".into(),
                bytes: render_config(&request.options, config)?.into_bytes(),
            },
            HomeFile {
                path: "AGENTS.md".into(),
                bytes: request.system_prompt.as_bytes().to_vec(),
            },
        ],
        symlinks,
        // Names select provider fallbacks; the runtime installs immutable archives by ID.
        skills: request
            .skills
            .iter()
            .cloned()
            .map(|mut skill| {
                skill.name = None;
                skill
            })
            .collect(),
    })
}

/// Render the unchanged bridge launch. Conversation resume stays on ACP.
// formal: core — Resolve the original credential plan and exact Home and Worktree before launch. | codex::home_plan::codex_launch_plan
pub fn render_launch(request: &AgentOpenRequest) -> Result<AgentLaunch> {
    validate_slot(&request.options.slot)?;
    let plan = credential_plan(&request.options)?;
    if !super::prepared_paths::codex_home_binding(
        AGENT_HOME_ROOT,
        &request.options.slot.0,
        &request.options.home_directory,
    ) || !valid_worktree_path(&request.options.working_directory)
    {
        return Err(WireValueError::Rejected(
            "Codex agent requires its own home and a worktree cwd".into(),
        ));
    }

    let mut env = std::collections::BTreeMap::from([(
        HOME_ENVIRONMENT_NAME.to_string(),
        request.options.home_directory.clone(),
    )]);
    let (program, args) = match plan {
        CodexLaunchPlan::IsolatedManaged => (
            "/usr/bin/python3",
            vec![
                "-I".into(),
                "-c".into(),
                include_str!("isolate_agent.py").into(),
                "outer".into(),
                request.options.home_directory.clone(),
                request.options.working_directory.clone(),
            ],
        ),
        CodexLaunchPlan::SharedManaged | CodexLaunchPlan::SharedCredential => {
            (BRIDGE_PROGRAM, Vec::new())
        }
    };
    match plan {
        CodexLaunchPlan::IsolatedManaged | CodexLaunchPlan::SharedManaged => {
            env.insert(
                MANAGED_PROXY_ENVIRONMENT_NAME.into(),
                PLACEHOLDER_CREDENTIAL.into(),
            );
        }
        CodexLaunchPlan::SharedCredential => {}
    }
    Ok(AgentLaunch {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        agent_id: request.options.slot.clone(),
        cwd: request.options.working_directory.clone(),
        home: request.options.home_directory.clone(),
        program: program.into(),
        // Existing conversation resume stays on the ACP load call.
        args,
        env,
    })
}

// formal: core — Apply the original allowed credential modes and their refusal. | codex::home_plan::codex_launch_plan
fn credential_plan(options: &RuntimeOptions) -> Result<CodexLaunchPlan> {
    codex_launch_plan(options.isolated_agent, options.own_credential).ok_or_else(|| {
        WireValueError::Rejected(
            "isolated agents require managed model access; shared provider credentials cannot be mounted".into(),
        )
    })
}

// formal: core — Refuse an invalid Agent slot before rendering or excluding a path. | codex::home_identity::codex_home_component
fn validate_slot(slot: &AgentSlot) -> Result<()> {
    if codex_home_component(slot.0.as_bytes()) {
        Ok(())
    } else {
        Err(WireValueError::Rejected("invalid Codex agent slot".into()))
    }
}

// formal: core — Keep empty and dot components and expose a seventh part for any excess path. | codex::home_identity::codex_worktree_shape
fn valid_worktree_path(value: &str) -> bool {
    let parts: Vec<_> = value.splitn(7, '/').collect();
    codex_worktree_shape(&parts)
}
