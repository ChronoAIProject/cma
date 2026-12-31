use cma_sandbox_contract::agent_provider::ModelConnectionServices;
use cma_sandbox_domain::binding::profile::{baseline_service_union, is_baseline_integration_service};
use cma_sandbox_domain::credential::service_reaches::{before, service_has_value};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;
use cma_types::ServiceId;
use cma_sandbox_domain::binding::profile::append_binding_refusal;
use cma_sandbox_domain::binding::profile::{first_retained_skill_update, same_retained_runtime_configuration};
use cma_sandbox_contract::provider_selection::AgentProvider;
use cma_sandbox_domain::binding::profile::{
    same_binding_environment, same_binding_negotiation, same_binding_profile, BindingEnvironmentPlan,
    BindingFieldRefusal, BindingProfilePlan, SessionAffinity,
};
use cma_sandbox_domain::profiles::{
    AgentProfileContent, ModelAccess, PermissionLevel, SandboxProfileContent, ThinkingEffort,
    WorkspaceLocation, WorkspaceProfileContent,
};
use cma_types::SubjectId;
use vstd::prelude::*;

verus! {

fn environment_fixture(keep_alive: bool) -> (environment: BindingEnvironmentPlan)
    ensures environment.always_keep_alive == keep_alive,
{
    BindingEnvironmentPlan {
        always_keep_alive: keep_alive,
        sandbox: SandboxProfileContent {
            cpu_millis: 500, memory_mib: 512, runtime_image: None, service_scopes: Vec::new(),
            agent_provider: AgentProvider::Codex, model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 1, max_agents_per_workspace: 1, workspace_profiles: Vec::new(),
            software_install_commands: Vec::new(), environment_variables: Vec::new(),
        },
        workspace: WorkspaceProfileContent {
            location: WorkspaceLocation::Directory { name: "workspace".to_owned() },
            name: "workspace".to_owned(), setup_commands: Vec::new(), agent_profiles: Vec::new(),
        },
    }
}

pub fn check_binding_environment_equality(left: &BindingEnvironmentPlan, right: &BindingEnvironmentPlan) {
    let equal = same_binding_environment(left, right);
    assert(equal ==> left.always_keep_alive == right.always_keep_alive); // checks binding_environment_equality_rule with binding_profile_equality_client::check_binding_environment_equality in binding_profile_equality::binding_profile_compares_exact_nested_environment
    assert(equal ==> left.sandbox.memory_mib == right.sandbox.memory_mib && left.workspace.name@ == right.workspace.name@);
    let ordinary = environment_fixture(false);
    let pinned = environment_fixture(true);
    let replay = same_binding_environment(&ordinary, &ordinary);
    let changed = same_binding_environment(&ordinary, &pinned);
    assert(replay && !changed);
}

pub fn check_binding_negotiation_equality(
    offered: &[String], retained: &[String], refused: &[BindingFieldRefusal], other: &[BindingFieldRefusal],
) {
    let equal = same_binding_negotiation(offered, retained, refused, other);
    assert(equal ==> offered@.len() == retained@.len() && refused@.len() == other@.len()); // checks binding_negotiation_equality_rule with binding_profile_equality_client::check_binding_negotiation_equality in binding_profile_equality::binding_negotiation_keeps_order_and_exact_fields
    let none: Vec<BindingFieldRefusal> = Vec::new();
    let mut one: Vec<BindingFieldRefusal> = Vec::new();
    one.push(BindingFieldRefusal { field: "field".to_owned(), reason: "reason".to_owned() });
    let empty: Vec<String> = Vec::new();
    let replay = same_binding_negotiation(empty.as_slice(), empty.as_slice(), none.as_slice(), none.as_slice());
    let distinct = same_binding_negotiation(empty.as_slice(), empty.as_slice(), none.as_slice(), one.as_slice());
    assert(replay && !distinct);
}

fn profile_fixture(organization_owned: bool) -> (profile: BindingProfilePlan)
    ensures profile.organization_owned == organization_owned,
{
    BindingProfilePlan {
        configuration_digest: None, queue_lifetime_seconds: None, session_affinity: SessionAffinity::SourceUser,
        organization_owned, owner: SubjectId("owner".to_owned()), name: "profile".to_owned(),
        profile_digest: "digest".to_owned(), environment: None,
        agent: AgentProfileContent {
            isolated_agent: false, model: None, thinking_effort: ThinkingEffort::High,
            permission_level: PermissionLevel::Guarded, skills: Vec::new(), system_prompt: "recorded".to_owned(),
        },
        honoured: Vec::new(), refused: Vec::new(),
    }
}

pub fn check_binding_profile_equality(left: &BindingProfilePlan, right: &BindingProfilePlan) {
    let equal = same_binding_profile(left, right);
    assert(equal ==> left.organization_owned == right.organization_owned); // checks binding_profile_equality_rule with binding_profile_equality_client::check_binding_profile_equality in binding_profile_equality::binding_profile_compares_exact_nested_environment
    assert(equal ==> left.owner.0@ == right.owner.0@ && left.profile_digest@ == right.profile_digest@
        && left.queue_lifetime_seconds == right.queue_lifetime_seconds
        && (left.configuration_digest is None) == (right.configuration_digest is None)
        && (left.environment is None) == (right.environment is None));
    let personal = profile_fixture(false);
    let organization = profile_fixture(true);
    let replay = same_binding_profile(&personal, &personal);
    let different = same_binding_profile(&personal, &organization);
    assert(replay && !different);
}

pub fn check_pinned_runtime_configuration(left: &BindingProfilePlan, right: &BindingProfilePlan) {
    let equal = same_retained_runtime_configuration(left, right);
    assert(equal ==> left.organization_owned == right.organization_owned); // checks retained_runtime_configuration_rule with binding_profile_equality_client::check_pinned_runtime_configuration in binding_profile_equality::pinned_runtime_configuration_uses_only_exact_runtime_fields
    assert(equal ==> left.owner.0@ == right.owner.0@ && left.session_affinity == right.session_affinity);
}

pub fn check_binding_sender_context(
    profile: &BindingProfilePlan,
) {
    let enabled = profile.verified_sender_context_enabled();
    proof { reveal_strlit("environment.verified_sender_context"); }
    let ghost exact_field = exists|i: int| 0 <= i < profile.honoured@.len()
        && (#[trigger] profile.honoured@[i])@ == "environment.verified_sender_context"@;
    assert(enabled ==> exact_field); // checks binding_sender_context_rule with binding_profile_equality_client::check_binding_sender_context in binding_profile_equality::sender_context_requires_the_exact_honoured_field
}

pub fn check_first_retained_skill_update(original: &BindingProfilePlan, requested: &BindingProfilePlan) {
    if let Some((id, _, _)) = first_retained_skill_update(original, requested) {
        let ghost retained_id = exists|i: int| 0 <= i < original.agent.skills@.len()
            && (#[trigger] original.agent.skills@[i]).id.0@ == id@;
        assert(retained_id); // checks first_retained_skill_update_rule with binding_profile_equality_client::check_first_retained_skill_update in binding_profile_equality::first_changed_skill_requires_the_entire_original_list
        assert(original.agent.skills@.len() == requested.agent.skills@.len());
    }
}

pub fn check_appended_binding_refusal(mut rows: Vec<BindingFieldRefusal>, field: &str, reason: String) {
    let ghost before = rows@;
    let ghost expected_reason = reason@;
    append_binding_refusal(&mut rows, field, reason);
    assert(rows@.last().reason@ == expected_reason); // checks appended_binding_refusal_rule with binding_profile_equality_client::check_appended_binding_refusal in binding_profile_equality::negotiation_refusal_preserves_original_rows_and_exact_text
    assert(rows@.len() == before.len() + 1 && rows@.take(before.len() as int) == before);
    assert(rows@.last().field@ == field@);
}

pub fn check_baseline_integration_service(service: &ServiceId, routes: ModelConnectionServices) {
    let included = is_baseline_integration_service(service, routes);
    assert(included ==> service.0@ != routes.subscription@); // checks baseline_integration_service_rule with binding_profile_equality_client::check_baseline_integration_service in binding_profile_equality::baseline_services_keep_existing_grants_and_exclude_provider_routes
    assert(included ==> service.0@ != routes.managed@ && service.0@ != routes.legacy_managed@);
}

pub fn check_baseline_service_union() {
    let retained = vec![ServiceId("b".to_owned()), ServiceId("b".to_owned())];
    let candidates = vec![ServiceId("c".to_owned()), ServiceId("a".to_owned())];
    let routes = ModelConnectionServices { managed: "b", legacy_managed: "x", subscription: "c" };
    let result = baseline_service_union(&retained, &candidates, routes);
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("c");
        reveal_strlit("x");
        vstd::string::is_ascii_spec_bytes("a");
        vstd::string::is_ascii_spec_bytes("b");
        vstd::string::is_ascii_spec_bytes("c");
        assert(encode_utf8(retained@[0].0@) == "b".spec_bytes());
        assert(encode_utf8(candidates@[1].0@) == "a".spec_bytes());
        assert("a".spec_bytes() =~= seq![97u8]);
        assert("b".spec_bytes() =~= seq![98u8]);
        assert("c".spec_bytes() =~= seq![99u8]);
    }
    assert(service_has_value(result@, "b".spec_bytes())); // checks baseline_service_union_rule with binding_profile_equality_client::check_baseline_service_union in binding_profile_equality::baseline_services_keep_existing_grants_and_exclude_provider_routes
    assert(service_has_value(result@, "a".spec_bytes()));
    let rejected = vec![ServiceId("c".to_owned())];
    let empty: &[ServiceId] = &[];
    let excluded = baseline_service_union(empty, &rejected, routes);
    assert(excluded@.len() == 0) by {
        if excluded@.len() > 0 {
            let query = encode_utf8(excluded@[0].0@);
            assert(service_has_value(excluded@, query));
            assert(empty@.len() == 0);
            assert(rejected@.len() == 1 && rejected@[0].0@ == routes.subscription@);
        }
    }
    assert forall|i: int, j: int| #![trigger result@[i], result@[j]] 0 <= i < j < result@.len() implies
        before(encode_utf8(result@[i].0@), encode_utf8(result@[j].0@)) by { }
}

}
