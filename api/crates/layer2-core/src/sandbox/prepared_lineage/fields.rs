//! Ordered, complete projections from the legacy stored records.

use super::equality::Field;
use crate::profiles::{
    AgentProfileContent, AgentProfileSnapshot, AgentProvider, EnvironmentVariable, ModelAccess,
    PermissionLevel, SandboxProfileContent, SandboxProfileSnapshot, SkillRef, SkillSource,
    ThinkingEffort, WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
};
use crate::sandbox::{
    ProvisioningExecution, ResolvedAgentSkill, RuntimeBinding, SandboxOrigin, WarmAgent,
    WarmSandbox, WarmSandboxPlan, WarmSandboxState, WarmWorkspace, WarmWorkspacePlan,
};
use cma_sandbox_domain::profiles::ProfileRef;
use crate::ids::{AgentProfileId, ServiceId, WorkspaceProfileId};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fields_spec.rs");

// Projection — Append just this field to the existing ordered stream.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures put_prepared_field_rule(old(output)@, final(output)@, field),
))]
pub fn put<'a>(output: &mut Vec<Field<'a>>, field: Field<'a>) {
    output.push(field);
}

// Projection — Keep the length and text at each original position.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_strings_projection(old(output)@, final(output)@, value),
))]
pub fn strings<'a>(output: &mut Vec<Field<'a>>, value: &'a [String]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + strings_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        put(output, Field::Text(value[index].as_str()));
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(strings_prefix(value@, index as int + 1) =~=
                strings_prefix(value@, index as int) + seq![FieldValue::Text(value@[index as int]@)]);
        }
        index += 1;
    }
}

// Projection — Keep the length and every original service ID in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_services_projection(old(output)@, final(output)@, value),
))]
pub fn services<'a>(output: &mut Vec<Field<'a>>, value: &'a [ServiceId]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + services_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        put(output, Field::Text(value[index].0.as_str()));
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(services_prefix(value@, index as int + 1) =~=
                services_prefix(value@, index as int) + seq![FieldValue::Text(value@[index as int].0@)]);
        }
        index += 1;
    }
}

// Projection — Keep both the original Agent Profile ID and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_agent_ref_projection(old(output)@, final(output)@, value),
))]
pub fn agent_ref<'a>(output: &mut Vec<Field<'a>>, value: &'a ProfileRef<AgentProfileId>) {
    let ProfileRef { id, revision } = value;
    put(output, Field::Text(id.0.as_str()));
    put(output, Field::Number(*revision as u64));
}

// Projection — Keep the length and each Agent Profile reference in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_agent_refs_projection(old(output)@, final(output)@, value),
))]
pub fn agent_refs<'a>(output: &mut Vec<Field<'a>>, value: &'a [ProfileRef<AgentProfileId>]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + agent_refs_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        agent_ref(output, &value[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(agent_refs_prefix(value@, index as int + 1) =~=
                agent_refs_prefix(value@, index as int) + agent_ref_fields(&value@[index as int]));
        }
        index += 1;
    }
}

// Projection — Keep both the original Workspace Profile ID and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_workspace_ref_projection(old(output)@, final(output)@, value),
))]
pub fn workspace_ref<'a>(output: &mut Vec<Field<'a>>, value: &'a ProfileRef<WorkspaceProfileId>) {
    let ProfileRef { id, revision } = value;
    put(output, Field::Text(id.0.as_str()));
    put(output, Field::Number(*revision as u64));
}

// Projection — Keep the length and each Workspace Profile reference in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_workspace_refs_projection(old(output)@, final(output)@, value),
))]
pub fn workspace_refs<'a>(
    output: &mut Vec<Field<'a>>,
    value: &'a [ProfileRef<WorkspaceProfileId>],
) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + workspace_refs_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        workspace_ref(output, &value[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(workspace_refs_prefix(value@, index as int + 1) =~=
                workspace_refs_prefix(value@, index as int) + workspace_ref_fields(&value@[index as int]));
        }
        index += 1;
    }
}

// Projection — Keep the skill origin, ID and optional version.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_skill_ref_projection(old(output)@, final(output)@, value),
))]
pub fn skill_ref<'a>(output: &mut Vec<Field<'a>>, value: &'a SkillRef) {
    let SkillRef {
        id,
        source,
        version,
    } = value;
    put(
        output,
        Field::Tag(match source {
            SkillSource::Ornn => 0,
        }),
    );
    put(output, Field::Text(id.0.as_str()));
    put(
        output,
        Field::OptionalText(match version {
            Some(text) => Some(text.as_str()),
            None => None,
        }),
    );
}

// Projection — Keep the length and every skill reference in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_skill_refs_projection(old(output)@, final(output)@, value),
))]
pub fn skill_refs<'a>(output: &mut Vec<Field<'a>>, value: &'a [SkillRef]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + skill_refs_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        skill_ref(output, &value[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(skill_refs_prefix(value@, index as int + 1) =~=
                skill_refs_prefix(value@, index as int) + skill_ref_fields(&value@[index as int]));
        }
        index += 1;
    }
}

// Projection — Project every field of the original Agent Profile snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_agent_projection(old(output)@, final(output)@, value),
))]
pub fn agent<'a>(output: &mut Vec<Field<'a>>, value: &'a AgentProfileSnapshot) {
    let AgentProfileSnapshot {
        id,
        revision,
        digest,
        content,
    } = value;
    let AgentProfileContent {
        isolated_agent,
        model,
        thinking_effort,
        permission_level,
        system_prompt,
        skills,
    } = content;
    put(output, Field::Text(id.0.as_str()));
    put(output, Field::Number(*revision as u64));
    put(output, Field::Text(digest.as_str()));
    put(output, Field::Flag(*isolated_agent));
    put(
        output,
        Field::OptionalText(match model {
            Some(text) => Some(text.as_str()),
            None => None,
        }),
    );
    put(
        output,
        Field::Tag(match thinking_effort {
            ThinkingEffort::Minimal => 0,
            ThinkingEffort::Low => 1,
            ThinkingEffort::Medium => 2,
            ThinkingEffort::High => 3,
            ThinkingEffort::XHigh => 4,
        }),
    );
    put(
        output,
        Field::Tag(match permission_level {
            PermissionLevel::Guarded => 0,
            PermissionLevel::Autonomous => 1,
        }),
    );
    put(output, Field::Text(system_prompt.as_str()));
    skill_refs(output, skills);
}

// Projection — Keep the length and every original Agent Profile snapshot in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_agent_profiles_projection(old(output)@, final(output)@, value),
))]
pub fn agent_profiles<'a>(output: &mut Vec<Field<'a>>, value: &'a [AgentProfileSnapshot]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + agent_profiles_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        agent(output, &value[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(agent_profiles_prefix(value@, index as int + 1) =~=
                agent_profiles_prefix(value@, index as int) + agent_fields(&value@[index as int]));
        }
        index += 1;
    }
}

// Projection — Keep the location tag and every field of its actual variant.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_location_projection(old(output)@, final(output)@, value),
))]
pub fn location<'a>(output: &mut Vec<Field<'a>>, value: &'a WorkspaceLocation) {
    match value {
        WorkspaceLocation::RepositorySnapshot {
            url,
            reference,
            connection_id,
        } => {
            put(output, Field::Tag(0));
            put(output, Field::Text(url.as_str()));
            put(
                output,
                Field::OptionalText(match reference {
                    Some(text) => Some(text.as_str()),
                    None => None,
                }),
            );
            put(
                output,
                Field::OptionalText(match connection_id {
                    Some(text) => Some(text.as_str()),
                    None => None,
                }),
            );
        }
        WorkspaceLocation::PublicRepositorySnapshot {
            url,
            commit,
            operation_id,
        } => {
            put(output, Field::Tag(1));
            put(output, Field::Text(url.as_str()));
            put(output, Field::Text(commit.as_str()));
            put(output, Field::Text(operation_id.as_str()));
        }
        WorkspaceLocation::GitRepository { url, reference } => {
            put(output, Field::Tag(2));
            put(output, Field::Text(url.as_str()));
            put(
                output,
                Field::OptionalText(match reference {
                    Some(text) => Some(text.as_str()),
                    None => None,
                }),
            );
        }
        WorkspaceLocation::Directory { name } => {
            put(output, Field::Tag(3));
            put(output, Field::Text(name.as_str()));
        }
    }
}

// Projection — Project every field of the original Workspace Profile snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_workspace_projection(old(output)@, final(output)@, value),
))]
pub fn workspace<'a>(output: &mut Vec<Field<'a>>, value: &'a WorkspaceProfileSnapshot) {
    let WorkspaceProfileSnapshot {
        id,
        revision,
        digest,
        content,
    } = value;
    let WorkspaceProfileContent {
        name,
        location: saved_location,
        setup_commands,
        agent_profiles,
    } = content;
    put(output, Field::Text(id.0.as_str()));
    put(output, Field::Number(*revision as u64));
    put(output, Field::Text(digest.as_str()));
    put(output, Field::Text(name.as_str()));
    location(output, saved_location);
    strings(output, setup_commands);
    agent_refs(output, agent_profiles);
}

// Projection — Keep both the original variable name and value.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_variable_projection(old(output)@, final(output)@, value),
))]
pub fn variable<'a>(output: &mut Vec<Field<'a>>, value: &'a EnvironmentVariable) {
    let EnvironmentVariable {
        name,
        value: variable_value,
    } = value;
    put(output, Field::Text(name.as_str()));
    put(output, Field::Text(variable_value.as_str()));
}

// Projection — Keep the length and every original environment variable in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_variables_projection(old(output)@, final(output)@, value),
))]
pub fn variables<'a>(output: &mut Vec<Field<'a>>, value: &'a [EnvironmentVariable]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + variables_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        variable(output, &value[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(variables_prefix(value@, index as int + 1) =~=
                variables_prefix(value@, index as int) + variable_fields(&value@[index as int]));
        }
        index += 1;
    }
}

// Projection — Project every field of the original Sandbox Profile snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_sandbox_projection(old(output)@, final(output)@, value),
))]
pub fn sandbox<'a>(output: &mut Vec<Field<'a>>, value: &'a SandboxProfileSnapshot) {
    let SandboxProfileSnapshot {
        id,
        revision,
        digest,
        always_on,
        content,
    } = value;
    let SandboxProfileContent {
        cpu_millis,
        memory_mib,
        runtime_image,
        agent_provider,
        model_access,
        max_workspaces,
        max_agents_per_workspace,
        service_scopes,
        workspace_profiles,
        software_install_commands,
        environment_variables,
    } = content;
    put(output, Field::Text(id.0.as_str()));
    put(output, Field::Number(*revision as u64));
    put(output, Field::Text(digest.as_str()));
    put(output, Field::OptionalFlag(*always_on));
    put(output, Field::Number(*cpu_millis as u64));
    put(output, Field::Number(*memory_mib as u64));
    put(
        output,
        Field::OptionalText(match runtime_image {
            Some(text) => Some(text.as_str()),
            None => None,
        }),
    );
    put(
        output,
        Field::Tag(match agent_provider {
            AgentProvider::Codex => 0,
        }),
    );
    put(
        output,
        Field::Tag(match model_access {
            ModelAccess::ChronoaiManaged => 0,
            ModelAccess::OwnCredentials => 1,
        }),
    );
    put(output, Field::Number(*max_workspaces as u64));
    put(output, Field::Number(*max_agents_per_workspace as u64));
    services(output, service_scopes);
    workspace_refs(output, workspace_profiles);
    strings(output, software_install_commands);
    variables(output, environment_variables);
}

// Projection — Keep the full Workspace snapshot and ordered Agent snapshots.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_workspace_plan_projection(old(output)@, final(output)@, value),
))]
pub fn workspace_plan<'a>(output: &mut Vec<Field<'a>>, value: &'a WarmWorkspacePlan) {
    let WarmWorkspacePlan { profile, agents } = value;
    workspace(output, profile);
    agent_profiles(output, agents);
}

// Projection — Keep the length and every Workspace plan in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_workspace_plans_projection(old(output)@, final(output)@, value),
))]
pub fn workspace_plans<'a>(output: &mut Vec<Field<'a>>, value: &'a [WarmWorkspacePlan]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + workspace_plans_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        workspace_plan(output, &value[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(workspace_plans_prefix(value@, index as int + 1) =~=
                workspace_plans_prefix(value@, index as int) + workspace_plan_fields(&value@[index as int]));
        }
        index += 1;
    }
}

// Projection — Keep every profile, the ordered reaches and original execution settings.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_plan_projection(old(output)@, final(output)@, value),
))]
pub fn plan<'a>(output: &mut Vec<Field<'a>>, value: &'a WarmSandboxPlan) {
    let WarmSandboxPlan {
        profile,
        workspaces,
        reaches,
        runtime_version,
        execution,
    } = value;
    let ProvisioningExecution {
        command_timeout_seconds,
        total_timeout_seconds,
        clone_depth,
    } = execution;
    put(output, Field::Text(runtime_version.as_str()));
    put(output, Field::Number(*command_timeout_seconds));
    put(output, Field::Number(*total_timeout_seconds));
    put(output, Field::Number(*clone_depth as u64));
    sandbox(output, profile);
    workspace_plans(output, workspaces);
    services(output, reaches);
}

// Projection — Keep every field of the resolved skill including optional name.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_skill_projection(old(output)@, final(output)@, value),
))]
pub fn skill<'a>(output: &mut Vec<Field<'a>>, value: &'a ResolvedAgentSkill) {
    let ResolvedAgentSkill {
        source,
        id,
        name,
        version,
        archive_sha256,
    } = value;
    put(
        output,
        Field::Tag(match source {
            SkillSource::Ornn => 0,
        }),
    );
    put(output, Field::Text(id.0.as_str()));
    put(
        output,
        Field::OptionalText(match name {
            Some(text) => Some(text.as_str()),
            None => None,
        }),
    );
    put(output, Field::Text(version.as_str()));
    put(output, Field::Text(archive_sha256.as_str()));
}

// Projection — Keep the length and each original resolved skill in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_skills_projection(old(output)@, final(output)@, value),
))]
pub fn skills<'a>(output: &mut Vec<Field<'a>>, value: &'a [ResolvedAgentSkill]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + skills_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        skill(output, &value[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(skills_prefix(value@, index as int + 1) =~=
                skills_prefix(value@, index as int) + skill_fields(&value@[index as int]));
        }
        index += 1;
    }
}

// Projection — Distinguish absent skills from a present ordered skill list.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_optional_skills_projection(old(output)@, final(output)@, value),
))]
pub fn optional_skills<'a>(
    output: &mut Vec<Field<'a>>,
    value: &'a Option<Vec<ResolvedAgentSkill>>,
) {
    put(output, Field::Flag(value.is_some()));
    if let Some(skills) = value {
        self::skills(output, skills);
    }
}

// Projection — Keep both IDs, the optional conversation and the optional ordered skills.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_warm_agent_projection(old(output)@, final(output)@, value),
))]
pub fn warm_agent<'a>(output: &mut Vec<Field<'a>>, value: &'a WarmAgent) {
    let WarmAgent {
        id,
        worktree_id,
        conversation_id,
        skills,
    } = value;
    put(output, Field::Text(id.0.as_str()));
    put(output, Field::Text(worktree_id.0.as_str()));
    put(
        output,
        Field::OptionalText(match conversation_id {
            Some(text) => Some(text.as_str()),
            None => None,
        }),
    );
    optional_skills(output, skills);
}

// Projection — Keep the length and each original warm Agent in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_warm_agents_projection(old(output)@, final(output)@, value),
))]
pub fn warm_agents<'a>(output: &mut Vec<Field<'a>>, value: &'a [WarmAgent]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + warm_agents_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        warm_agent(output, &value[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(warm_agents_prefix(value@, index as int + 1) =~=
                warm_agents_prefix(value@, index as int) + warm_agent_fields(&value@[index as int]));
        }
        index += 1;
    }
}

// Projection — Keep the ID, optional commit, readiness and ordered Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_warm_workspace_projection(old(output)@, final(output)@, value),
))]
pub fn warm_workspace<'a>(output: &mut Vec<Field<'a>>, value: &'a WarmWorkspace) {
    let WarmWorkspace {
        id,
        resolved_commit,
        setup_ready,
        agents,
    } = value;
    put(output, Field::Text(id.0.as_str()));
    put(
        output,
        Field::OptionalText(match resolved_commit {
            Some(text) => Some(text.as_str()),
            None => None,
        }),
    );
    put(output, Field::Flag(*setup_ready));
    warm_agents(output, agents);
}

// Projection — Keep the length and every original warm Workspace in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_warm_workspaces_projection(old(output)@, final(output)@, value),
))]
pub fn warm_workspaces<'a>(output: &mut Vec<Field<'a>>, value: &'a [WarmWorkspace]) {
    put(output, Field::Length(value.len()));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost header = field_values(output@);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            header =~= field_values(old(output)@).push(FieldValue::Length(value.len())),
            field_values(output@) =~= header + warm_workspaces_prefix(value@, index as int),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        warm_workspace(output, &value[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(warm_workspaces_prefix(value@, index as int + 1) =~=
                warm_workspaces_prefix(value@, index as int) + warm_workspace_fields(&value@[index as int]));
        }
        index += 1;
    }
}

// Projection — Keep every field of the original runtime binding.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_runtime_binding_projection(old(output)@, final(output)@, value),
))]
pub fn runtime_binding<'a>(output: &mut Vec<Field<'a>>, value: &'a RuntimeBinding) {
    let RuntimeBinding {
        boot_id,
        runtime_id,
        runtime_version,
        provision_generation,
        bound_at,
    } = value;
    put(
        output,
        Field::OptionalText(match boot_id {
            Some(text) => Some(text.as_str()),
            None => None,
        }),
    );
    put(output, Field::Text(runtime_id.as_str()));
    put(output, Field::Text(runtime_version.as_str()));
    put(output, Field::OptionalNumber(*provision_generation));
    put(output, Field::Text(bound_at.as_str()));
}

// Projection — Keep the original optional runtime and full binding when present.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_runtime_projection(old(output)@, final(output)@, value),
))]
pub fn runtime<'a>(output: &mut Vec<Field<'a>>, value: &'a Option<RuntimeBinding>) {
    put(output, Field::Flag(value.is_some()));
    if let Some(value) = value {
        runtime_binding(output, value);
    }
}

// Projection — Keep every reservation field outside the separately observed original Home.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_reservation_projection(old(output)@, final(output)@, value),
))]
pub fn reservation<'a>(output: &mut Vec<Field<'a>>, value: &'a WarmSandbox) {
    let WarmSandbox {
        id,
        plan: saved_plan,
        state,
        runtime: saved_runtime,
        home: _,
        workspaces,
        installed_request_sha256,
        revision,
        created_at,
        updated_at,
    } = value;
    put(output, Field::Text(id.0.as_str()));
    put(
        output,
        Field::Tag(match state {
            WarmSandboxState::Preparing => 0,
            WarmSandboxState::Bootstrapping => 1,
            WarmSandboxState::Ready => 2,
            WarmSandboxState::Claimed => 3,
            WarmSandboxState::Retiring => 4,
            WarmSandboxState::Retired => 5,
        }),
    );
    put(output, Field::Number(*revision));
    put(output, Field::Text(created_at.as_str()));
    put(output, Field::Text(updated_at.as_str()));
    put(
        output,
        Field::OptionalText(match installed_request_sha256 {
            Some(text) => Some(text.as_str()),
            None => None,
        }),
    );
    runtime(output, saved_runtime);
    plan(output, saved_plan);
    warm_workspaces(output, workspaces);
}

// Projection — Keep the exact origin variant and its original coordinate.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prepared_origin_projection(old(output)@, final(output)@, value),
))]
pub fn origin<'a>(output: &mut Vec<Field<'a>>, value: &'a SandboxOrigin) {
    match value {
        SandboxOrigin::Manual => {
            put(output, Field::Tag(0));
        }
        SandboxOrigin::Trigger { launch_id } => {
            put(output, Field::Tag(1));
            put(output, Field::Text(launch_id.as_str()));
        }
        SandboxOrigin::Lifecycle { operation_id } => {
            put(output, Field::Tag(2));
            put(output, Field::Text(operation_id.as_str()));
        }
    }
}
