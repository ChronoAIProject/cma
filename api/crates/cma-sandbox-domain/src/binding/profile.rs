use crate::credential::service_reaches::{
    append_service_names, canonical_service_names, own_service_ids,
};
use crate::profiles::{AgentProfileContent, SandboxProfileContent, WorkspaceProfileContent};
use cma_sandbox_contract::agent_provider::ModelConnectionServices;
use cma_types::{ServiceId, SubjectId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_equality_spec.rs");
use crate::profiles::{
    agent::same_agent_profile,
    sandbox::same_sandbox_profile,
    workspace::{same_location_text, same_workspace_profile},
};

pub use super::profile_rules::{
    effective_binding_queue_lifetime, retained_configuration_digest, valid_queue_lifetime,
    SessionAffinity,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const VERIFIED_SENDER_CONTEXT: &str = "environment.verified_sender_context";

impl BindingProfilePlan {
    /// The existing negotiation list is also the retained opt-in policy. No new
    /// persisted field is needed, so previous readers can recover admitted work.
    #[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures binding_sender_context_rule(self, enabled)))]
    pub fn verified_sender_context_enabled(&self) -> bool {
        self.honoured.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(enabled: bool => ensures enabled == (field@ == VERIFIED_SENDER_CONTEXT@)))]
            |field: &String| field.as_str() == VERIFIED_SENDER_CONTEXT,
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingFieldRefusal {
    pub field: String,
    pub reason: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingEnvironmentPlan {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub always_keep_alive: bool,
    pub sandbox: SandboxProfileContent,
    pub workspace: WorkspaceProfileContent,
}

impl BindingEnvironmentPlan {
    // formal: core — Resolve the exact retained and eligible service names in canonical order. | binding::profile::baseline_service_union
    pub fn include_baseline_services(&mut self, baseline: Vec<ServiceId>) {
        let routes = self.sandbox.agent_provider.connection_services();
        let services = &mut self.sandbox.service_scopes;
        *services = baseline_service_union(services, &baseline, routes);
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingProfilePlan {
    /// Caller configuration digest excluding independent input policies.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub configuration_digest: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub queue_lifetime_seconds: Option<u32>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "SessionAffinity::is_default")
    )]
    pub session_affinity: SessionAffinity,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub organization_owned: bool,
    pub owner: SubjectId,
    pub name: String,
    pub profile_digest: String,
    pub environment: Option<BindingEnvironmentPlan>,
    pub agent: AgentProfileContent,
    pub honoured: Vec<String>,
    pub refused: Vec<BindingFieldRefusal>,
}

impl BindingProfilePlan {
    // formal: core — Forward the exact optional and legacy digest text.
    pub fn configuration_digest(&self) -> &str {
        retained_configuration_digest(self.configuration_digest.as_deref(), &self.profile_digest)
    }
    /// Waiting policy for newly admitted messages; retained commands keep their deadline.
    // formal: core — Forward the exact retained optional lifetime.
    pub fn effective_queue_lifetime_seconds(&self) -> u32 {
        effective_binding_queue_lifetime(self.queue_lifetime_seconds)
    }

    // formal: core — Convert the caller's reason once and append the exact refusal. | binding::profile::append_binding_refusal
    pub fn refuse(&mut self, field: &str, reason: impl Into<String>) {
        append_binding_refusal(&mut self.refused, field, reason.into());
    }
}

impl PartialEq for BindingEnvironmentPlan {
    // formal: core — Compare both retained environment profiles and the exact keepalive flag. | same_binding_environment
    fn eq(&self, other: &Self) -> bool {
        same_binding_environment(self, other)
    }
}

impl PartialEq for BindingProfilePlan {
    // formal: core — Compare the retained profile and ordered negotiation without projection. | same_binding_profile
    fn eq(&self, other: &Self) -> bool {
        same_binding_profile(self, other)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures binding_environment_equality_rule(left, right, equal)))]
pub fn same_binding_environment(
    left: &BindingEnvironmentPlan,
    right: &BindingEnvironmentPlan,
) -> bool {
    left.always_keep_alive == right.always_keep_alive
        && same_sandbox_profile(&left.sandbox, &right.sandbox)
        && same_workspace_profile(&left.workspace, &right.workspace)
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures binding_negotiation_equality_rule(left_honoured, right_honoured, left_refused, right_refused, equal)))]
pub fn same_binding_negotiation(
    left_honoured: &[String],
    right_honoured: &[String],
    left_refused: &[BindingFieldRefusal],
    right_refused: &[BindingFieldRefusal],
) -> bool {
    if left_honoured.len() != right_honoured.len() || left_refused.len() != right_refused.len() {
        return false;
    }
    let mut honour = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant honour <= left_honoured.len(),
            left_honoured.len() == right_honoured.len(),
            left_refused.len() == right_refused.len(),
            forall|i: int| 0 <= i < honour ==> #[trigger] left_honoured@[i]@ == right_honoured@[i]@,
        decreases left_honoured.len() - honour,
    ))]
    while honour < left_honoured.len() {
        if left_honoured[honour].as_str() != right_honoured[honour].as_str() {
            return false;
        }
        honour += 1;
    }

    let mut refusal = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant refusal <= left_refused.len(),
            left_refused.len() == right_refused.len(),
            honoured_fields_match(left_honoured@, right_honoured@),
            forall|i: int| 0 <= i < refusal ==> #[trigger] refusal_identity(&left_refused@[i]) == refusal_identity(&right_refused@[i]),
        decreases left_refused.len() - refusal,
    ))]
    while refusal < left_refused.len() {
        let before = &left_refused[refusal];
        let after = &right_refused[refusal];
        if before.field.as_str() != after.field.as_str()
            || before.reason.as_str() != after.reason.as_str()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(refusal_identity(&left_refused@[refusal as int])
                    != refusal_identity(&right_refused@[refusal as int]));
            }
            return false;
        }
        refusal += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures binding_profile_equality_rule(left, right, equal)))]
pub fn same_binding_profile(left: &BindingProfilePlan, right: &BindingProfilePlan) -> bool {
    let same_environment = match (&left.environment, &right.environment) {
        (None, None) => true,
        (Some(left), Some(right)) => same_binding_environment(left, right),
        _ => false,
    };
    same_environment
        && left.organization_owned == right.organization_owned
        && left.owner.as_str() == right.owner.as_str()
        && left.name.as_str() == right.name.as_str()
        && left.profile_digest.as_str() == right.profile_digest.as_str()
        && same_location_text(&left.configuration_digest, &right.configuration_digest)
        && left.queue_lifetime_seconds == right.queue_lifetime_seconds
        && left.session_affinity as u8 == right.session_affinity as u8
        && same_agent_profile(&left.agent, &right.agent)
        && same_binding_negotiation(
            &left.honoured,
            &right.honoured,
            &left.refused,
            &right.refused,
        )
}

/// Compare the five settings that are pinned while reconfiguring a binding.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures retained_runtime_configuration_rule(original, requested, equal)))]
pub fn same_retained_runtime_configuration(
    original: &BindingProfilePlan,
    requested: &BindingProfilePlan,
) -> bool {
    let environment_matches = match (&original.environment, &requested.environment) {
        (None, None) => true,
        (Some(left), Some(right)) => same_binding_environment(left, right),
        _ => false,
    };
    environment_matches
        && same_agent_profile(&original.agent, &requested.agent)
        && original.session_affinity as u8 == requested.session_affinity as u8
        && original.owner.as_str() == requested.owner.as_str()
        && original.organization_owned == requested.organization_owned
}

/// Return the first changed version only when the original skill list is still addressed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_retained_skill_update_rule(original, requested, result)))]
pub fn first_retained_skill_update(
    original: &BindingProfilePlan,
    requested: &BindingProfilePlan,
) -> Option<(String, String, String)> {
    let environment_matches = match (&original.environment, &requested.environment) {
        (None, None) => true,
        (Some(left), Some(right)) => same_binding_environment(left, right),
        _ => false,
    };
    let current = &original.agent;
    let proposed = &requested.agent;
    if !environment_matches
        || original.session_affinity as u8 != requested.session_affinity as u8
        || original.owner.as_str() != requested.owner.as_str()
        || original.organization_owned != requested.organization_owned
        || current.isolated_agent != proposed.isolated_agent
        || !same_location_text(&current.model, &proposed.model)
        || current.thinking_effort as u8 != proposed.thinking_effort as u8
        || current.permission_level as u8 != proposed.permission_level as u8
        || current.system_prompt.as_str() != proposed.system_prompt.as_str()
        || current.skills.len() != proposed.skills.len()
    {
        return None;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= original.agent.skills.len(),
            original.agent.skills.len() == requested.agent.skills.len(),
            skill_update_settings_match(original, requested),
            forall|i: int| 0 <= i < index ==> skill_update_slot_matches(&original.agent, &requested.agent, i),
        decreases original.agent.skills.len() - index,
    ))]
    while index < original.agent.skills.len() {
        let installed = &original.agent.skills[index];
        let desired = &requested.agent.skills[index];
        if installed.source as u8 != desired.source as u8
            || installed.id.as_str() != desired.id.as_str()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!skill_update_slot_matches(&original.agent, &requested.agent, index as int));
                assert(!skill_update_slots_match(&original.agent, &requested.agent));
                assert(first_retained_skill_update_rule(original, requested, None));
            }
            return None;
        }
        index += 1;
    }

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(skill_update_slots_match(&original.agent, &requested.agent));
    }
    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= original.agent.skills.len(),
            original.agent.skills.len() == requested.agent.skills.len(),
            skill_update_settings_match(original, requested),
            skill_update_slots_match(&original.agent, &requested.agent),
            forall|i: int| 0 <= i < index ==> skill_update_version_matches(&original.agent, &requested.agent, i),
        decreases original.agent.skills.len() - index,
    ))]
    while index < original.agent.skills.len() {
        let installed = &original.agent.skills[index];
        let desired = &requested.agent.skills[index];
        if !same_location_text(&installed.version, &desired.version) {
            let old = match &installed.version {
                Some(version) => version.as_str().to_owned(),
                None => String::new(),
            };
            let new = match &desired.version {
                Some(version) => version.as_str().to_owned(),
                None => String::new(),
            };
            let id = installed.id.as_str().to_owned();
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!skill_update_version_matches(&original.agent, &requested.agent, index as int));
                assert(old@ == retained_version_text(&original.agent.skills@[index as int].version));
                assert(new@ == retained_version_text(&requested.agent.skills@[index as int].version));
                assert(first_changed_skill_at(&original.agent, &requested.agent, index as int));
                assert(exists|i: int| #[trigger] first_changed_skill_at(&original.agent, &requested.agent, i)
                    && id@ == original.agent.skills@[i].id.0@
                    && old@ == retained_version_text(&original.agent.skills@[i].version)
                    && new@ == retained_version_text(&requested.agent.skills@[i].version));
                assert(first_retained_skill_update_rule(original, requested, Some((id, old, new))));
            }
            return Some((id, old, new));
        }
        index += 1;
    }
    None
}

/// Keep the existing ordered negotiation evidence and add the supplied refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures appended_binding_refusal_rule(old(refused)@, final(refused)@, field@, reason@)))]
pub fn append_binding_refusal(refused: &mut Vec<BindingFieldRefusal>, field: &str, reason: String) {
    refused.push(BindingFieldRefusal {
        field: field.to_owned(),
        reason,
    });
}

/// Baseline integration services cannot replace one of the provider's model routes.
#[cfg_attr(verus_keep_ghost, verus_spec(integration => ensures baseline_integration_service_rule(service, routes, integration)))]
pub fn is_baseline_integration_service(
    service: &ServiceId,
    routes: ModelConnectionServices,
) -> bool {
    !routes.contains(service.as_str())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures baseline_service_union_rule(retained@, baseline@, routes, result@)
))]
pub fn baseline_service_union(
    retained: &[ServiceId],
    baseline: &[ServiceId],
    routes: ModelConnectionServices,
) -> Vec<ServiceId> {
    let mut names = Vec::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost empty = names@; }
    append_service_names(&mut names, retained);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn append_names_membership(
            old_names: Seq<&str>, names: Seq<&str>, services: Seq<ServiceId>, query: Seq<u8>,
        )
            requires names_appended(old_names, names, services),
            ensures has_value(names, query) <==> has_value(old_names, query) || service_has_value(services, query),
        {
            assert(names.len() == old_names.len() + services.len());
            if has_value(names, query) {
                let i = choose|i: int| 0 <= i < names.len() && #[trigger] vstd::utf8::encode_utf8(names[i]@) == query;
                if i < old_names.len() {
                    assert(names[i]@ == old_names[i]@);
                    assert(has_value(old_names, query));
                } else {
                    let j = i - old_names.len();
                    assert(names[i]@ == services[j].0@);
                    assert(service_has_value(services, query));
                }
            }
            if has_value(old_names, query) {
                let i = choose|i: int| 0 <= i < old_names.len() && #[trigger] vstd::utf8::encode_utf8(old_names[i]@) == query;
                assert(names[i] == old_names[i]);
                assert(has_value(names, query));
            }
            if service_has_value(services, query) {
                let i = choose|i: int| 0 <= i < services.len() && #[trigger] vstd::utf8::encode_utf8(services[i].0@) == query;
                assert(names[old_names.len() + i]@ == services[i].0@);
                assert(has_value(names, query));
            }
        }

        assert forall|query: Seq<u8>| #[trigger] has_value(names@, query)
            <==> (service_has_value(retained@, query) || eligible_baseline_name(baseline@, 0, routes, query)) by {
            append_names_membership(empty, names@, retained@, query);
        }
    }
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant next <= baseline.len(),
            forall|query: Seq<u8>| #[trigger] has_value(names@, query)
                <==> (service_has_value(retained@, query) || eligible_baseline_name(baseline@, next as int, routes, query)),
        decreases baseline.len() - next,
    ))]
    while next < baseline.len() {
        let service = &baseline[next];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = names@; }
        let name = service.as_str();
        let allowed = is_baseline_integration_service(service, routes);
        if allowed {
            names.push(name);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn baseline_prefix_add_one(
                baseline: Seq<ServiceId>, count: int, routes: ModelConnectionServices, query: Seq<u8>,
            )
                requires 0 <= count < baseline.len(),
                ensures eligible_baseline_name(baseline, count + 1, routes, query)
                    <==> eligible_baseline_name(baseline, count, routes, query)
                        || (vstd::utf8::encode_utf8(baseline[count].0@) == query && baseline_route_allowed(baseline[count], routes)),
            {
                if eligible_baseline_name(baseline, count + 1, routes, query) {
                    let index = choose|i: int| 0 <= i < count + 1
                        && vstd::utf8::encode_utf8((#[trigger] baseline[i]).0@) == query
                        && baseline_route_allowed(baseline[i], routes);
                    if index < count {
                        assert(eligible_baseline_name(baseline, count, routes, query));
                    }
                }
                if eligible_baseline_name(baseline, count, routes, query) {
                    let index = choose|i: int| 0 <= i < count
                        && vstd::utf8::encode_utf8((#[trigger] baseline[i]).0@) == query
                        && baseline_route_allowed(baseline[i], routes);
                    assert(index < count + 1);
                }
                if vstd::utf8::encode_utf8(baseline[count].0@) == query && baseline_route_allowed(baseline[count], routes) {
                    assert(eligible_baseline_name(baseline, count + 1, routes, query));
                }
            }

            proof fn push_membership(values: Seq<&str>, value: &str, query: Seq<u8>)
                ensures has_value(values.push(value), query) <==> has_value(values, query) || vstd::utf8::encode_utf8(value@) == query,
            {
                let extended = values.push(value);
                if has_value(extended, query) {
                    let index = choose|index: int| 0 <= index < extended.len() && #[trigger] vstd::utf8::encode_utf8(extended[index]@) == query;
                    if index < values.len() {
                        assert(vstd::utf8::encode_utf8(values[index]@) == query);
                    }
                }
                if has_value(values, query) {
                    let index = choose|index: int| 0 <= index < values.len() && #[trigger] vstd::utf8::encode_utf8(values[index]@) == query;
                    assert(vstd::utf8::encode_utf8(extended[index]@) == query);
                }
                if vstd::utf8::encode_utf8(value@) == query {
                    assert(vstd::utf8::encode_utf8(extended[values.len() as int]@) == query);
                }
            }

            assert forall|query: Seq<u8>| #[trigger] has_value(names@, query)
                <==> (service_has_value(retained@, query)
                    || eligible_baseline_name(baseline@, next as int + 1, routes, query)) by {
                baseline_prefix_add_one(baseline@, next as int, routes, query);
                if allowed {
                    assert(names@ =~= previous.push(name));
                    push_membership(previous, name, query);
                }
            }
        }
        next += 1;
    }

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original = names@; }
    let canonical = canonical_service_names(names);
    let result = own_service_ids(&canonical);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn owned_match_borrowed(owned: Seq<ServiceId>, borrowed: Seq<&str>)
            requires owned_names_match(owned, borrowed),
            ensures
                forall|query: Seq<u8>| #[trigger] service_has_value(owned, query) <==> has_value(borrowed, query),
                strictly_sorted(borrowed) ==> forall|i: int, j: int| #![trigger owned[i], owned[j]]
                    0 <= i < j < owned.len() ==> before(vstd::utf8::encode_utf8(owned[i].0@), vstd::utf8::encode_utf8(owned[j].0@)),
        {
            assert(owned.len() == borrowed.len());
            assert forall|i: int| 0 <= i < owned.len() implies #[trigger] owned[i].0@ == borrowed[i]@ by {}
            assert forall|query: Seq<u8>| #[trigger] service_has_value(owned, query) <==> has_value(borrowed, query) by {
                if service_has_value(owned, query) {
                    let i = choose|i: int| 0 <= i < owned.len() && #[trigger] vstd::utf8::encode_utf8(owned[i].0@) == query;
                    assert(vstd::utf8::encode_utf8(borrowed[i]@) == query);
                }
                if has_value(borrowed, query) {
                    let i = choose|i: int| 0 <= i < borrowed.len() && #[trigger] vstd::utf8::encode_utf8(borrowed[i]@) == query;
                    assert(vstd::utf8::encode_utf8(owned[i].0@) == query);
                }
            }
            if strictly_sorted(borrowed) {
                assert forall|i: int, j: int| 0 <= i < j < owned.len()
                    implies #[trigger] before(vstd::utf8::encode_utf8(owned[i].0@), vstd::utf8::encode_utf8(owned[j].0@)) by {
                    assert(before(vstd::utf8::encode_utf8(borrowed[i]@), vstd::utf8::encode_utf8(borrowed[j]@)));
                }
            }
        }

        owned_match_borrowed(result@, canonical@);
        assert forall|query: Seq<u8>| #[trigger] service_has_value(result@, query)
            <==> (service_has_value(retained@, query)
                || eligible_baseline_name(baseline@, baseline.len() as int, routes, query)) by {
            assert(has_value(canonical@, query) == has_value(original, query));
        }
    }
    result
}
