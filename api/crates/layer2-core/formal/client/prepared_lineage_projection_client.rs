use layer2_core::sandbox::{field_values, prepared_field_value, Field};
use layer2_core::sandbox::prepared_lineage_fields::*;
use layer2_core::profiles::{AgentProfileRef, AgentProfileSnapshot, EnvironmentVariable, SandboxProfileSnapshot, SkillRef, WorkspaceLocation, WorkspaceProfileRef, WorkspaceProfileSnapshot};
use layer2_core::sandbox::{ResolvedAgentSkill, RuntimeBinding, SandboxOrigin, WarmAgent, WarmSandbox, WarmSandboxPlan, WarmWorkspace, WarmWorkspacePlan};
use layer2_core::ids::ServiceId;
use vstd::prelude::*;

verus! {

pub fn check_put<'a>(field: Field<'a>) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + seq![prepared_field_value(&field)];
    put(&mut output, field);
    assert(field_values(output@) =~= expected); // checks put_prepared_field_rule with prepared_lineage_projection_client::check_put in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_strings<'a>(value: &'a [String]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + strings_fields(value@);
    strings(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_strings_projection with prepared_lineage_projection_client::check_strings in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_services<'a>(value: &'a [ServiceId]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + services_fields(value@);
    services(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_services_projection with prepared_lineage_projection_client::check_services in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_agent_ref<'a>(value: &'a AgentProfileRef) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + agent_ref_fields(value);
    agent_ref(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_agent_ref_projection with prepared_lineage_projection_client::check_agent_ref in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_agent_refs<'a>(value: &'a [AgentProfileRef]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + agent_refs_fields(value@);
    agent_refs(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_agent_refs_projection with prepared_lineage_projection_client::check_agent_refs in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_workspace_ref<'a>(value: &'a WorkspaceProfileRef) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + workspace_ref_fields(value);
    workspace_ref(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_workspace_ref_projection with prepared_lineage_projection_client::check_workspace_ref in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_workspace_refs<'a>(value: &'a [WorkspaceProfileRef]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + workspace_refs_fields(value@);
    workspace_refs(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_workspace_refs_projection with prepared_lineage_projection_client::check_workspace_refs in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_skill_ref<'a>(value: &'a SkillRef) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + skill_ref_fields(value);
    skill_ref(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_skill_ref_projection with prepared_lineage_projection_client::check_skill_ref in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_skill_refs<'a>(value: &'a [SkillRef]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + skill_refs_fields(value@);
    skill_refs(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_skill_refs_projection with prepared_lineage_projection_client::check_skill_refs in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_agent<'a>(value: &'a AgentProfileSnapshot) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + agent_fields(value);
    agent(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_agent_projection with prepared_lineage_projection_client::check_agent in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_agent_profiles<'a>(value: &'a [AgentProfileSnapshot]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + agent_profiles_fields(value@);
    agent_profiles(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_agent_profiles_projection with prepared_lineage_projection_client::check_agent_profiles in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_location<'a>(value: &'a WorkspaceLocation) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + location_fields(value);
    location(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_location_projection with prepared_lineage_projection_client::check_location in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_workspace<'a>(value: &'a WorkspaceProfileSnapshot) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + workspace_fields(value);
    workspace(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_workspace_projection with prepared_lineage_projection_client::check_workspace in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_variable<'a>(value: &'a EnvironmentVariable) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + variable_fields(value);
    variable(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_variable_projection with prepared_lineage_projection_client::check_variable in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_variables<'a>(value: &'a [EnvironmentVariable]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + variables_fields(value@);
    variables(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_variables_projection with prepared_lineage_projection_client::check_variables in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_sandbox<'a>(value: &'a SandboxProfileSnapshot) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + sandbox_fields(value);
    sandbox(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_sandbox_projection with prepared_lineage_projection_client::check_sandbox in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_workspace_plan<'a>(value: &'a WarmWorkspacePlan) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + workspace_plan_fields(value);
    workspace_plan(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_workspace_plan_projection with prepared_lineage_projection_client::check_workspace_plan in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_workspace_plans<'a>(value: &'a [WarmWorkspacePlan]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + workspace_plans_fields(value@);
    workspace_plans(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_workspace_plans_projection with prepared_lineage_projection_client::check_workspace_plans in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_plan<'a>(value: &'a WarmSandboxPlan) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + plan_fields(value);
    plan(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_plan_projection with prepared_lineage_projection_client::check_plan in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_skill<'a>(value: &'a ResolvedAgentSkill) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + skill_fields(value);
    skill(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_skill_projection with prepared_lineage_projection_client::check_skill in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_skills<'a>(value: &'a [ResolvedAgentSkill]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + skills_fields(value@);
    skills(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_skills_projection with prepared_lineage_projection_client::check_skills in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_optional_skills<'a>(value: &'a Option<Vec<ResolvedAgentSkill>>) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + optional_skills_fields(value);
    optional_skills(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_optional_skills_projection with prepared_lineage_projection_client::check_optional_skills in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_warm_agent<'a>(value: &'a WarmAgent) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + warm_agent_fields(value);
    warm_agent(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_warm_agent_projection with prepared_lineage_projection_client::check_warm_agent in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_warm_agents<'a>(value: &'a [WarmAgent]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + warm_agents_fields(value@);
    warm_agents(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_warm_agents_projection with prepared_lineage_projection_client::check_warm_agents in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_warm_workspace<'a>(value: &'a WarmWorkspace) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + warm_workspace_fields(value);
    warm_workspace(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_warm_workspace_projection with prepared_lineage_projection_client::check_warm_workspace in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_warm_workspaces<'a>(value: &'a [WarmWorkspace]) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + warm_workspaces_fields(value@);
    warm_workspaces(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_warm_workspaces_projection with prepared_lineage_projection_client::check_warm_workspaces in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_runtime_binding<'a>(value: &'a RuntimeBinding) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + runtime_binding_fields(value);
    runtime_binding(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_runtime_binding_projection with prepared_lineage_projection_client::check_runtime_binding in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_runtime<'a>(value: &'a Option<RuntimeBinding>) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + runtime_fields(value);
    runtime(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_runtime_projection with prepared_lineage_projection_client::check_runtime in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_reservation<'a>(value: &'a WarmSandbox) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + reservation_fields(value);
    reservation(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_reservation_projection with prepared_lineage_projection_client::check_reservation in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

pub fn check_origin<'a>(value: &'a SandboxOrigin) {
    let mut output = Vec::new();
    output.push(Field::Tag(253));
    let ghost before = field_values(output@);
    let ghost expected = before + origin_fields(value);
    origin(&mut output, value);
    assert(field_values(output@) =~= expected); // checks prepared_origin_projection with prepared_lineage_projection_client::check_origin in prepared_lineage::actual_reservation_compares_home_and_complete_ordered_records
}

} // verus!
