use cma_gateway::binding_schema::*;
use vstd::prelude::*;

verus! {

fn check_legacy_binding_index(collection: &str, name: Option<&str>, legacy: &str, key: Option<(usize, i32)>) {
    let actual = legacy_binding_index(collection, name, legacy, key);
    let name_matches = legacy_binding_index("binding_conversations", Some("old"), "old", None);
    let key_matches = legacy_binding_index("binding_conversations", None, "old", Some((1, 1)));
    let other_collection = legacy_binding_index("provider_bindings", Some("old"), "old", Some((1, 1)));
    proof {
        reveal_strlit("binding_conversations");
        reveal_strlit("provider_bindings");
    }
    assert(name_matches && key_matches && !other_collection // checks legacy_binding_index_rule with binding_schema_cases::check_legacy_binding_index in binding_documents::binding_startup_observes_only_confirmed_index_definitions
        && (actual <==> collection@ == "binding_conversations"@
            && ((match name { Some(source) => source@ == legacy@, None => false }) || key == Some((1usize, 1i32)))));
}

fn check_binding_index_action(name: Option<&str>) {
    let exact = binding_index_action(BindingIndexObservation::Present, true, name);
    let unique = binding_index_action(BindingIndexObservation::Missing, true, Some("unique"));
    let query = binding_index_action(BindingIndexObservation::Missing, false, Some("query"));
    let drift = binding_index_action(BindingIndexObservation::Drift, true, Some("other"));
    assert((exact matches BindingIndexAction::Observe(observed) && observed == name) // checks binding_index_action_rule with binding_schema_cases::check_binding_index_action in binding_documents::binding_startup_observes_only_confirmed_index_definitions
        && unique is MissingUnique && query is MissingQuery && drift is Mismatch);
}

}
