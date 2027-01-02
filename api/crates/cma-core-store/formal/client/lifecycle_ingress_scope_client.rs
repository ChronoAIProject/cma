use cma_core_store::agent_lifecycle_operations::winner::rules::{ingress_scope_matches, IngressScope};
use vstd::prelude::*;

verus! {

fn a_winner_names_the_original_scope() {
    let named = ingress_scope_matches(Some("owner"), IngressScope::Scoped(Some("scope")), "owner", "scope", "key");
    let legacy = ingress_scope_matches(Some("owner"), IngressScope::Legacy(Some("key")), "owner", "scope", "key");
    let foreign = ingress_scope_matches(Some("other"), IngressScope::Scoped(Some("scope")), "owner", "scope", "key");
    let wrong_scope = ingress_scope_matches(Some("owner"), IngressScope::Scoped(Some("other")), "owner", "scope", "key");
    let unreadable = ingress_scope_matches(Some("owner"), IngressScope::Scoped(None), "owner", "scope", "key");
    let wrong_key = ingress_scope_matches(Some("owner"), IngressScope::Legacy(Some("other")), "owner", "scope", "key");
    proof {
        reveal_strlit("owner"); reveal_strlit("scope"); reveal_strlit("key"); reveal_strlit("other");
    }
    assert(named && legacy && !foreign && !wrong_scope && !unreadable && !wrong_key); // checks ingress_scope_rule with lifecycle_ingress_scope_client::a_winner_names_the_original_scope in lifecycle_winner::a_returned_winner_must_belong_to_its_owner_and_scope
}

}
