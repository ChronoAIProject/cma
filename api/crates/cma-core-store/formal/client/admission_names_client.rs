use cma_core_store::sandbox_storage::admission_names::rules::{live_name_lookup, unoccupied_name};
use vstd::prelude::*;

verus! {
    pub fn linked_unoccupied_name(candidate: u64, live_row: Option<u64>) {
        let choice = unoccupied_name(candidate, live_row);
        let available = unoccupied_name::<_, u64>(49, None);
        let taken = unoccupied_name(49, Some(3));
        let ghost exact_result =
            ((choice is None) <==> (live_row is Some))
            && (choice matches Some(name) ==> name == candidate)
            && available == Some(49) && taken is None;
        assert(exact_result); // checks unoccupied_name_rule with admission_names_client::linked_unoccupied_name in admission_names::name_availability_keeps_the_exact_candidate
    }

    pub fn linked_live_name_lookup(owner: &str, name: &str) {
        let plan = live_name_lookup(owner, name);
        let scoped = live_name_lookup("account", "research-2");
        let ghost exact =
            plan.owner.0@ == "owner"@ && plan.owner.1@ == owner@
            && plan.name.0@ == "name"@ && plan.name.1@ == name@
            && plan.retired_at@ == "retired_at"@
            && plan.projection.0@ == "_id"@ && plan.projection.1 == 1
            && scoped.owner.1@ == "account"@ && scoped.name.1@ == "research-2"@;
        assert(exact); // checks live_name_lookup_rule with admission_names_client::linked_live_name_lookup in admission_names::live_lookup_keeps_both_identities_and_the_retired_marker
    }
}
