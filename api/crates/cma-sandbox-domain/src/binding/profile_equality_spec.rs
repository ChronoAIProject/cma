use crate::profiles::{
    agent::{agent_profile_equality_rule, agent_profile_settings, retained_optional_text},
    sandbox::sandbox_profile_equality_rule,
    workspace::workspace_profile_equality_rule,
};

verus! {

pub open spec fn binding_environment_equality_rule(
    left: &BindingEnvironmentPlan, right: &BindingEnvironmentPlan, equal: bool,
) -> bool {
    equal == (left.always_keep_alive == right.always_keep_alive
        && sandbox_profile_equality_rule(&left.sandbox, &right.sandbox, true)
        && workspace_profile_equality_rule(&left.workspace, &right.workspace, true))
}

pub open spec fn honoured_fields_match(left: Seq<String>, right: Seq<String>) -> bool {
    left.len() == right.len()
        && forall|i: int| 0 <= i < left.len() ==> #[trigger] left[i]@ == right[i]@
}

pub open spec fn refusal_identity(row: &BindingFieldRefusal) -> (Seq<char>, Seq<char>) {
    (row.field@, row.reason@)
}

pub open spec fn refused_fields_match(
    left: Seq<BindingFieldRefusal>, right: Seq<BindingFieldRefusal>,
) -> bool {
    left.len() == right.len()
        && forall|i: int| 0 <= i < left.len()
            ==> #[trigger] refusal_identity(&left[i]) == refusal_identity(&right[i])
}

pub open spec fn binding_negotiation_equality_rule(
    left_honoured: &[String], right_honoured: &[String],
    left_refused: &[BindingFieldRefusal], right_refused: &[BindingFieldRefusal], equal: bool,
) -> bool {
    equal == (honoured_fields_match(left_honoured@, right_honoured@)
        && refused_fields_match(left_refused@, right_refused@))
}

pub open spec fn retained_binding_profile_identity(value: &BindingProfilePlan)
    -> (bool, Seq<char>, Seq<char>, Seq<char>, Option<Seq<char>>, Option<u32>, SessionAffinity)
{
    (value.organization_owned, value.owner.0@, value.name@, value.profile_digest@,
        retained_optional_text(&value.configuration_digest), value.queue_lifetime_seconds, value.session_affinity)
}

pub open spec fn binding_profile_equality_rule(
    left: &BindingProfilePlan, right: &BindingProfilePlan, equal: bool,
) -> bool {
    let environment_equal = match (&left.environment, &right.environment) {
        (None, None) => true,
        (Some(before), Some(after)) => binding_environment_equality_rule(before, after, true),
        _ => false,
    };
    equal == (retained_binding_profile_identity(left) == retained_binding_profile_identity(right)
        && environment_equal && agent_profile_equality_rule(&left.agent, &right.agent, true)
        && honoured_fields_match(left.honoured@, right.honoured@)
        && refused_fields_match(left.refused@, right.refused@))
}

pub open spec fn retained_runtime_configuration_rule(
    original: &BindingProfilePlan, requested: &BindingProfilePlan, equal: bool,
) -> bool {
    let environment = match (&original.environment, &requested.environment) {
        (None, None) => true,
        (Some(left), Some(right)) => binding_environment_equality_rule(left, right, true),
        _ => false,
    };
    equal == (environment
        && agent_profile_equality_rule(&original.agent, &requested.agent, true)
        && original.session_affinity == requested.session_affinity
        && original.owner.0@ == requested.owner.0@
        && original.organization_owned == requested.organization_owned)
}

pub open spec fn binding_sender_context_rule(
    profile: &BindingProfilePlan, enabled: bool,
) -> bool {
    enabled == (exists|index: int| 0 <= index < profile.honoured@.len()
        && (#[trigger] profile.honoured@[index])@ == VERIFIED_SENDER_CONTEXT@)
}

pub open spec fn skill_update_settings_match(
    left: &BindingProfilePlan, right: &BindingProfilePlan,
) -> bool {
    let environment = match (&left.environment, &right.environment) {
        (None, None) => true,
        (Some(left), Some(right)) => binding_environment_equality_rule(left, right, true),
        _ => false,
    };
    environment && left.session_affinity == right.session_affinity
        && left.owner.0@ == right.owner.0@ && left.organization_owned == right.organization_owned
        && agent_profile_settings(&left.agent) == agent_profile_settings(&right.agent)
}

pub open spec fn skill_update_slot_matches(
    left: &AgentProfileContent, right: &AgentProfileContent, index: int,
) -> bool {
    (left.skills@[index].source, left.skills@[index].id.0@)
        == (right.skills@[index].source, right.skills@[index].id.0@)
}

pub open spec fn skill_update_version_matches(
    left: &AgentProfileContent, right: &AgentProfileContent, index: int,
) -> bool {
    retained_optional_text(&left.skills@[index].version)
        == retained_optional_text(&right.skills@[index].version)
}

pub open spec fn retained_version_text(version: &Option<String>) -> Seq<char> {
    match version {
        Some(value) => value@,
        None => Seq::empty(),
    }
}

pub open spec fn skill_update_slots_match(left: &AgentProfileContent, right: &AgentProfileContent) -> bool {
    left.skills@.len() == right.skills@.len()
        && (forall|i: int| 0 <= i < left.skills@.len() ==> #[trigger] skill_update_slot_matches(left, right, i))
}

pub open spec fn first_changed_skill_at(left: &AgentProfileContent, right: &AgentProfileContent, index: int) -> bool {
    0 <= index < left.skills@.len()
        && !skill_update_version_matches(left, right, index)
        && (forall|i: int| 0 <= i < index ==> #[trigger] skill_update_version_matches(left, right, i))
}

pub open spec fn first_retained_skill_update_rule(
    original: &BindingProfilePlan,
    requested: &BindingProfilePlan,
    result: Option<(String, String, String)>,
) -> bool {
    let left = &original.agent;
    let right = &requested.agent;
    let slots = skill_update_slots_match(left, right);
    let same = forall|i: int| 0 <= i < left.skills@.len() ==> #[trigger] skill_update_version_matches(left, right, i);
    match result {
        None => !skill_update_settings_match(original, requested) || !slots || same,
        Some((id, old, new)) => skill_update_settings_match(original, requested) && slots
            && exists|index: int| #[trigger] first_changed_skill_at(left, right, index)
                && id@ == left.skills@[index].id.0@
                && old@ == retained_version_text(&left.skills@[index].version)
                && new@ == retained_version_text(&right.skills@[index].version),
    }
}

pub open spec fn appended_binding_refusal_rule(
    before: Seq<BindingFieldRefusal>, after: Seq<BindingFieldRefusal>, field: Seq<char>, reason: Seq<char>,
) -> bool {
    after.len() == before.len() + 1
        && after.take(before.len() as int) =~= before
        && refusal_identity(&after[before.len() as int]) == (field, reason)
}

pub open spec fn baseline_integration_service_rule(
    service: &ServiceId, routes: ModelConnectionServices, integration: bool,
) -> bool {
    let value = service.0@;
    integration == (value != routes.managed@ && value != routes.legacy_managed@ && value != routes.subscription@)
}

use crate::credential::service_reaches::{
    before, has_value, names_appended, owned_names_match, service_has_value, strictly_sorted,
};

pub open spec fn baseline_route_allowed(service: ServiceId, routes: ModelConnectionServices) -> bool {
    service.0@ != routes.managed@ && service.0@ != routes.legacy_managed@ && service.0@ != routes.subscription@
}

pub open spec fn eligible_baseline_name(
    baseline: Seq<ServiceId>, count: int, routes: ModelConnectionServices, query: Seq<u8>,
) -> bool {
    exists|i: int| 0 <= i < count
        && vstd::utf8::encode_utf8((#[trigger] baseline[i]).0@) == query
        && baseline_route_allowed(baseline[i], routes)
}

pub open spec fn baseline_service_union_rule(
    retained: Seq<ServiceId>, baseline: Seq<ServiceId>, routes: ModelConnectionServices,
    output: Seq<ServiceId>,
) -> bool {
    &&& forall|i: int, j: int| #![trigger output[i], output[j]]
        0 <= i < j < output.len()
            ==> before(vstd::utf8::encode_utf8(output[i].0@), vstd::utf8::encode_utf8(output[j].0@))
    &&& forall|query: Seq<u8>| #[trigger] service_has_value(output, query)
        <==> (service_has_value(retained, query)
            || eligible_baseline_name(baseline, baseline.len() as int, routes, query))
}

}
