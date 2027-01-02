use super::equality::{field_values, prepared_field_value, FieldValue};

verus! {

pub open spec fn put_prepared_field_rule(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, added: Field<'_>,
) -> bool {
    field_values(after) =~= field_values(before).push(prepared_field_value(&added))
}

pub open spec fn optional_text(value: &Option<String>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn strings_prefix(values: Seq<String>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        strings_prefix(values, index - 1) + seq![FieldValue::Text(values[index - 1]@)]
    }
}

pub open spec fn strings_fields(value: Seq<String>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + strings_prefix(value, value.len() as int)
}

pub open spec fn prepared_strings_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[String],
) -> bool {
    field_values(after) =~= field_values(before) + strings_fields(value@)
}

pub open spec fn services_prefix(values: Seq<ServiceId>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        services_prefix(values, index - 1) + seq![FieldValue::Text(values[index - 1].0@)]
    }
}

pub open spec fn services_fields(value: Seq<ServiceId>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + services_prefix(value, value.len() as int)
}

pub open spec fn prepared_services_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[ServiceId],
) -> bool {
    field_values(after) =~= field_values(before) + services_fields(value@)
}

pub open spec fn agent_ref_fields(value: &ProfileRef<AgentProfileId>) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.id.0@), FieldValue::Number(value.revision as u64)]
}

pub open spec fn prepared_agent_ref_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &ProfileRef<AgentProfileId>,
) -> bool {
    field_values(after) =~= field_values(before) + agent_ref_fields(value)
}

pub open spec fn agent_refs_prefix(values: Seq<ProfileRef<AgentProfileId>>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        agent_refs_prefix(values, index - 1) + agent_ref_fields(&values[index - 1])
    }
}

pub open spec fn agent_refs_fields(value: Seq<ProfileRef<AgentProfileId>>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + agent_refs_prefix(value, value.len() as int)
}

pub open spec fn prepared_agent_refs_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[ProfileRef<AgentProfileId>],
) -> bool {
    field_values(after) =~= field_values(before) + agent_refs_fields(value@)
}

pub open spec fn workspace_ref_fields(value: &ProfileRef<WorkspaceProfileId>) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.id.0@), FieldValue::Number(value.revision as u64)]
}

pub open spec fn prepared_workspace_ref_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &ProfileRef<WorkspaceProfileId>,
) -> bool {
    field_values(after) =~= field_values(before) + workspace_ref_fields(value)
}

pub open spec fn workspace_refs_prefix(values: Seq<ProfileRef<WorkspaceProfileId>>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        workspace_refs_prefix(values, index - 1) + workspace_ref_fields(&values[index - 1])
    }
}

pub open spec fn workspace_refs_fields(value: Seq<ProfileRef<WorkspaceProfileId>>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + workspace_refs_prefix(value, value.len() as int)
}

pub open spec fn prepared_workspace_refs_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[ProfileRef<WorkspaceProfileId>],
) -> bool {
    field_values(after) =~= field_values(before) + workspace_refs_fields(value@)
}

pub open spec fn skill_ref_fields(value: &SkillRef) -> Seq<FieldValue> {
    seq![FieldValue::Tag(match value.source { SkillSource::Ornn => 0 }), FieldValue::Text(value.id.0@), FieldValue::OptionalText(optional_text(&value.version))]
}

pub open spec fn prepared_skill_ref_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &SkillRef,
) -> bool {
    field_values(after) =~= field_values(before) + skill_ref_fields(value)
}

pub open spec fn skill_refs_prefix(values: Seq<SkillRef>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        skill_refs_prefix(values, index - 1) + skill_ref_fields(&values[index - 1])
    }
}

pub open spec fn skill_refs_fields(value: Seq<SkillRef>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + skill_refs_prefix(value, value.len() as int)
}

pub open spec fn prepared_skill_refs_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[SkillRef],
) -> bool {
    field_values(after) =~= field_values(before) + skill_refs_fields(value@)
}

pub open spec fn agent_fields(value: &AgentProfileSnapshot) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.id.0@), FieldValue::Number(value.revision as u64), FieldValue::Text(value.digest@), FieldValue::Flag(value.content.isolated_agent), FieldValue::OptionalText(optional_text(&value.content.model)), FieldValue::Tag(match value.content.thinking_effort { ThinkingEffort::Minimal => 0, ThinkingEffort::Low => 1, ThinkingEffort::Medium => 2, ThinkingEffort::High => 3, ThinkingEffort::XHigh => 4 }), FieldValue::Tag(match value.content.permission_level { PermissionLevel::Guarded => 0, PermissionLevel::Autonomous => 1 }), FieldValue::Text(value.content.system_prompt@)]
        + skill_refs_fields(value.content.skills@)
}

pub open spec fn prepared_agent_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &AgentProfileSnapshot,
) -> bool {
    field_values(after) =~= field_values(before) + agent_fields(value)
}

pub open spec fn agent_profiles_prefix(values: Seq<AgentProfileSnapshot>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        agent_profiles_prefix(values, index - 1) + agent_fields(&values[index - 1])
    }
}

pub open spec fn agent_profiles_fields(value: Seq<AgentProfileSnapshot>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + agent_profiles_prefix(value, value.len() as int)
}

pub open spec fn prepared_agent_profiles_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[AgentProfileSnapshot],
) -> bool {
    field_values(after) =~= field_values(before) + agent_profiles_fields(value@)
}

pub open spec fn location_fields(value: &WorkspaceLocation) -> Seq<FieldValue> {
    match value {
        WorkspaceLocation::RepositorySnapshot { url, reference, connection_id } => seq![FieldValue::Tag(0), FieldValue::Text(url@), FieldValue::OptionalText(optional_text(reference)), FieldValue::OptionalText(optional_text(connection_id))],
        WorkspaceLocation::PublicRepositorySnapshot { url, commit, operation_id } => seq![FieldValue::Tag(1), FieldValue::Text(url@), FieldValue::Text(commit@), FieldValue::Text(operation_id@)],
        WorkspaceLocation::GitRepository { url, reference } => seq![FieldValue::Tag(2), FieldValue::Text(url@), FieldValue::OptionalText(optional_text(reference))],
        WorkspaceLocation::Directory { name } => seq![FieldValue::Tag(3), FieldValue::Text(name@)],
    }
}

pub open spec fn prepared_location_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &WorkspaceLocation,
) -> bool {
    field_values(after) =~= field_values(before) + location_fields(value)
}

pub open spec fn workspace_fields(value: &WorkspaceProfileSnapshot) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.id.0@), FieldValue::Number(value.revision as u64), FieldValue::Text(value.digest@), FieldValue::Text(value.content.name@)]
        + location_fields(&value.content.location)
        + strings_fields(value.content.setup_commands@)
        + agent_refs_fields(value.content.agent_profiles@)
}

pub open spec fn prepared_workspace_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &WorkspaceProfileSnapshot,
) -> bool {
    field_values(after) =~= field_values(before) + workspace_fields(value)
}

pub open spec fn variable_fields(value: &EnvironmentVariable) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.name@), FieldValue::Text(value.value@)]
}

pub open spec fn prepared_variable_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &EnvironmentVariable,
) -> bool {
    field_values(after) =~= field_values(before) + variable_fields(value)
}

pub open spec fn variables_prefix(values: Seq<EnvironmentVariable>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        variables_prefix(values, index - 1) + variable_fields(&values[index - 1])
    }
}

pub open spec fn variables_fields(value: Seq<EnvironmentVariable>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + variables_prefix(value, value.len() as int)
}

pub open spec fn prepared_variables_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[EnvironmentVariable],
) -> bool {
    field_values(after) =~= field_values(before) + variables_fields(value@)
}

pub open spec fn sandbox_fields(value: &SandboxProfileSnapshot) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.id.0@), FieldValue::Number(value.revision as u64), FieldValue::Text(value.digest@), FieldValue::OptionalFlag(value.always_on), FieldValue::Number(value.content.cpu_millis as u64), FieldValue::Number(value.content.memory_mib as u64), FieldValue::OptionalText(optional_text(&value.content.runtime_image)), FieldValue::Tag(match value.content.agent_provider { AgentProvider::Codex => 0 }), FieldValue::Tag(match value.content.model_access { ModelAccess::ChronoaiManaged => 0, ModelAccess::OwnCredentials => 1 }), FieldValue::Number(value.content.max_workspaces as u64), FieldValue::Number(value.content.max_agents_per_workspace as u64)]
        + services_fields(value.content.service_scopes@)
        + workspace_refs_fields(value.content.workspace_profiles@)
        + strings_fields(value.content.software_install_commands@)
        + variables_fields(value.content.environment_variables@)
}

pub open spec fn prepared_sandbox_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &SandboxProfileSnapshot,
) -> bool {
    field_values(after) =~= field_values(before) + sandbox_fields(value)
}

pub open spec fn workspace_plan_fields(value: &WarmWorkspacePlan) -> Seq<FieldValue> {
    workspace_fields(&value.profile) + agent_profiles_fields(value.agents@)
}

pub open spec fn prepared_workspace_plan_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &WarmWorkspacePlan,
) -> bool {
    field_values(after) =~= field_values(before) + workspace_plan_fields(value)
}

pub open spec fn workspace_plans_prefix(values: Seq<WarmWorkspacePlan>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        workspace_plans_prefix(values, index - 1) + workspace_plan_fields(&values[index - 1])
    }
}

pub open spec fn workspace_plans_fields(value: Seq<WarmWorkspacePlan>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + workspace_plans_prefix(value, value.len() as int)
}

pub open spec fn prepared_workspace_plans_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[WarmWorkspacePlan],
) -> bool {
    field_values(after) =~= field_values(before) + workspace_plans_fields(value@)
}

pub open spec fn plan_fields(value: &WarmSandboxPlan) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.runtime_version@), FieldValue::Number(value.execution.command_timeout_seconds as u64), FieldValue::Number(value.execution.total_timeout_seconds as u64), FieldValue::Number(value.execution.clone_depth as u64)]
        + sandbox_fields(&value.profile)
        + workspace_plans_fields(value.workspaces@)
        + services_fields(value.reaches@)
}

pub open spec fn prepared_plan_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &WarmSandboxPlan,
) -> bool {
    field_values(after) =~= field_values(before) + plan_fields(value)
}

pub open spec fn skill_fields(value: &ResolvedAgentSkill) -> Seq<FieldValue> {
    seq![FieldValue::Tag(match value.source { SkillSource::Ornn => 0 }), FieldValue::Text(value.id.0@), FieldValue::OptionalText(optional_text(&value.name)), FieldValue::Text(value.version@), FieldValue::Text(value.archive_sha256@)]
}

pub open spec fn prepared_skill_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &ResolvedAgentSkill,
) -> bool {
    field_values(after) =~= field_values(before) + skill_fields(value)
}

pub open spec fn skills_prefix(values: Seq<ResolvedAgentSkill>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        skills_prefix(values, index - 1) + skill_fields(&values[index - 1])
    }
}

pub open spec fn skills_fields(value: Seq<ResolvedAgentSkill>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + skills_prefix(value, value.len() as int)
}

pub open spec fn prepared_skills_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[ResolvedAgentSkill],
) -> bool {
    field_values(after) =~= field_values(before) + skills_fields(value@)
}

pub open spec fn optional_skills_fields(value: &Option<Vec<ResolvedAgentSkill>>) -> Seq<FieldValue> {
    seq![FieldValue::Flag(value is Some)] + match value {
        Some(value) => skills_fields(value@),
        None => Seq::empty(),
    }
}

pub open spec fn prepared_optional_skills_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &Option<Vec<ResolvedAgentSkill>>,
) -> bool {
    field_values(after) =~= field_values(before) + optional_skills_fields(value)
}

pub open spec fn warm_agent_fields(value: &WarmAgent) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.id.0@), FieldValue::Text(value.worktree_id.0@), FieldValue::OptionalText(optional_text(&value.conversation_id))]
        + optional_skills_fields(&value.skills)
}

pub open spec fn prepared_warm_agent_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &WarmAgent,
) -> bool {
    field_values(after) =~= field_values(before) + warm_agent_fields(value)
}

pub open spec fn warm_agents_prefix(values: Seq<WarmAgent>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        warm_agents_prefix(values, index - 1) + warm_agent_fields(&values[index - 1])
    }
}

pub open spec fn warm_agents_fields(value: Seq<WarmAgent>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + warm_agents_prefix(value, value.len() as int)
}

pub open spec fn prepared_warm_agents_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[WarmAgent],
) -> bool {
    field_values(after) =~= field_values(before) + warm_agents_fields(value@)
}

pub open spec fn warm_workspace_fields(value: &WarmWorkspace) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.id.0@), FieldValue::OptionalText(optional_text(&value.resolved_commit)), FieldValue::Flag(value.setup_ready)]
        + warm_agents_fields(value.agents@)
}

pub open spec fn prepared_warm_workspace_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &WarmWorkspace,
) -> bool {
    field_values(after) =~= field_values(before) + warm_workspace_fields(value)
}

pub open spec fn warm_workspaces_prefix(values: Seq<WarmWorkspace>, index: int) -> Seq<FieldValue>
    decreases if index < 0 { 0 } else { index },
{
    if index <= 0 {
        Seq::empty()
    } else {
        warm_workspaces_prefix(values, index - 1) + warm_workspace_fields(&values[index - 1])
    }
}

pub open spec fn warm_workspaces_fields(value: Seq<WarmWorkspace>) -> Seq<FieldValue> {
    seq![FieldValue::Length(value.len() as usize)]
        + warm_workspaces_prefix(value, value.len() as int)
}

pub open spec fn prepared_warm_workspaces_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &[WarmWorkspace],
) -> bool {
    field_values(after) =~= field_values(before) + warm_workspaces_fields(value@)
}

pub open spec fn runtime_binding_fields(value: &RuntimeBinding) -> Seq<FieldValue> {
    seq![FieldValue::OptionalText(optional_text(&value.boot_id)), FieldValue::Text(value.runtime_id@), FieldValue::Text(value.runtime_version@), FieldValue::OptionalNumber(value.provision_generation), FieldValue::Text(value.bound_at@)]
}

pub open spec fn prepared_runtime_binding_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &RuntimeBinding,
) -> bool {
    field_values(after) =~= field_values(before) + runtime_binding_fields(value)
}

pub open spec fn runtime_fields(value: &Option<RuntimeBinding>) -> Seq<FieldValue> {
    seq![FieldValue::Flag(value is Some)] + match value {
        Some(value) => runtime_binding_fields(value),
        None => Seq::empty(),
    }
}

pub open spec fn prepared_runtime_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &Option<RuntimeBinding>,
) -> bool {
    field_values(after) =~= field_values(before) + runtime_fields(value)
}

pub open spec fn reservation_fields(value: &WarmSandbox) -> Seq<FieldValue> {
    seq![FieldValue::Text(value.id.0@), FieldValue::Tag(match value.state { WarmSandboxState::Preparing => 0, WarmSandboxState::Bootstrapping => 1, WarmSandboxState::Ready => 2, WarmSandboxState::Claimed => 3, WarmSandboxState::Retiring => 4, WarmSandboxState::Retired => 5 }), FieldValue::Number(value.revision as u64), FieldValue::Text(value.created_at@), FieldValue::Text(value.updated_at@), FieldValue::OptionalText(optional_text(&value.installed_request_sha256))]
        + runtime_fields(&value.runtime)
        + plan_fields(&value.plan)
        + warm_workspaces_fields(value.workspaces@)
}

pub open spec fn prepared_reservation_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &WarmSandbox,
) -> bool {
    field_values(after) =~= field_values(before) + reservation_fields(value)
}

pub open spec fn origin_fields(value: &SandboxOrigin) -> Seq<FieldValue> {
    match value {
        SandboxOrigin::Manual => seq![FieldValue::Tag(0)],
        SandboxOrigin::Trigger { launch_id } => seq![FieldValue::Tag(1), FieldValue::Text(launch_id@)],
        SandboxOrigin::Lifecycle { operation_id } => seq![FieldValue::Tag(2), FieldValue::Text(operation_id@)],
    }
}

pub open spec fn prepared_origin_projection(
    before: Seq<Field<'_>>, after: Seq<Field<'_>>, value: &SandboxOrigin,
) -> bool {
    field_values(after) =~= field_values(before) + origin_fields(value)
}

} // verus!
