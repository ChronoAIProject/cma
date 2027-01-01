use cma_types::resource_access::has_non_whitespace;
use vstd::laws_eq::obeys_deep_eq;
use vstd::std_specs::hash::{hash_set_inv, lemma_hash_set_insert_ensures_if_obeys_deep_eq};

verus! {

broadcast use vstd::std_specs::hash::group_hash_axioms;

pub open spec fn named_runtime(runtime: RuntimeEntry) -> bool {
    has_non_whitespace(runtime.runtime_id@) && runtime.generation > 0
}

pub open spec fn same_runtime(first: RuntimeEntry, second: RuntimeEntry) -> bool {
    first.runtime_id@ == second.runtime_id@ && first.generation == second.generation
}

/// One of the first entries has this ID, in any generation.
pub open spec fn listed_runtime_id(runtimes: Seq<RuntimeEntry>, end: int, id: Seq<char>) -> bool {
    exists |i: int| 0 <= i < end && (#[trigger] runtimes[i]).runtime_id@ == id
}

pub open spec fn inventory_error_rule(refusal: InventoryRefusal, error: CoreError) -> bool {
    match (refusal, error) {
        (InventoryRefusal::Time, CoreError::InvalidRequest(text)) => text@ == "runtime inventory requires an observation time"@,
        (InventoryRefusal::Entry, CoreError::InvalidRequest(text)) => text@ == "runtime inventory entries require an id and positive generation"@,
        (InventoryRefusal::Repeated, CoreError::InvalidState(text)) => text@ == "runtime inventory repeated an identity and generation"@,
        _ => false,
    }
}

pub open spec fn runtime_entry_rule(runtime: RuntimeEntry, valid: bool) -> bool {
    valid <==> named_runtime(runtime)
}

pub open spec fn inventory_refusal_rule(observed_at: &str, runtimes: Seq<RuntimeEntry>, refusal: Option<InventoryRefusal>) -> bool {
    refusal == if !has_non_whitespace(observed_at@) {
        Some(InventoryRefusal::Time)
    } else if exists |i: int| 0 <= i < runtimes.len() && !named_runtime(#[trigger] runtimes[i]) {
        Some(InventoryRefusal::Entry)
    } else if exists |i: int, j: int| 0 <= i < j < runtimes.len() && same_runtime(#[trigger] runtimes[i], #[trigger] runtimes[j]) {
        Some(InventoryRefusal::Repeated)
    } else {
        None
    }
}

} // verus!
