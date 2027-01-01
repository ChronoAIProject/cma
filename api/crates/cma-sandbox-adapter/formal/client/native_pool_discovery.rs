use cma_sandbox_adapter::discovery_policy::*;
use vstd::prelude::*;

verus! {

pub fn only_successful_inventory_observations_are_included() {
    let included = discovery_inventory_optional::<u8, u8>(Ok(7));
    let refused = discovery_inventory_optional::<u8, u8>(Err(11));
    assert(included == Some(7) && refused.is_none()); // checks discovery_inventory_optional_rule with native_pool_discovery::only_successful_inventory_observations_are_included in reflector_watch::reflector_pool_scope_keeps_the_original_template
}

pub fn retained_policy_and_admission_distinguish_the_same_missing_pool() {
    let pair = bound_definition_route(Some(7u8), Some(9u8), true);
    let retained = bound_definition_route(Some(7u8), None::<u8>, false);
    let required = bound_definition_route(Some(7u8), None::<u8>, true);
    let missing = bound_definition_route(None::<u8>, Some(9u8), false);
    let neither = bound_definition_route(None::<u8>, None::<u8>, true);
    let ghost preserves_pair = match pair {
        BoundDefinitionRoute::Pair(t, p) => t == 7 && p == 9,
        _ => false,
    };
    let ghost preserves_template = match retained {
        BoundDefinitionRoute::TemplateOnly(t) => t == 7,
        _ => false,
    };
    let ghost pool_only = match required {
        BoundDefinitionRoute::Absent { pool, template } => pool && !template,
        _ => false,
    };
    let ghost template_only = match missing {
        BoundDefinitionRoute::Absent { pool, template } => !pool && template,
        _ => false,
    };
    let ghost both = match neither {
        BoundDefinitionRoute::Absent { pool, template } => pool && template,
        _ => false,
    };
    assert(preserves_pair && preserves_template && pool_only && template_only && both); // checks bound_definition_route_rule with native_pool_discovery::retained_policy_and_admission_distinguish_the_same_missing_pool in reflector_watch::retained_pool_definition_routes_keep_original_evidence
}

pub fn missing_template_reconstruction_needs_the_original_nonempty_uid() {
    proof { reveal_strlit("uid"); reveal_strlit(""); }
    let original = discovery_template_uid(Some("uid"));
    let empty = discovery_template_uid(Some(""));
    let absent = discovery_template_uid(None);
    assert(original == Some("uid") && empty.is_none() && absent.is_none()); // checks discovery_template_uid_rule with native_pool_discovery::missing_template_reconstruction_needs_the_original_nonempty_uid in reflector_watch::retained_pool_definition_routes_keep_original_evidence
}

pub fn cached_verification_requires_the_actual_template() {
    let present = cached_template(Some(7u8));
    let absent = cached_template(None::<u8>);
    assert(present == Ok(7) && absent == Err(())); // checks cached_template_rule with native_pool_discovery::cached_verification_requires_the_actual_template in reflector_watch::retained_pool_definition_routes_keep_original_evidence
}

}
