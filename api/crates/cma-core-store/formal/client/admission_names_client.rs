use cma_core_store::sandbox_storage::admission_names::rules::unoccupied_name;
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
}
