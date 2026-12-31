use cma_core_store::sandbox_storage::admission_names::rules::{first_candidate, live_name_lookup, name_lookup_result, name_step, unoccupied_name, NameCandidate, NameMode, NameStep};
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

    pub fn linked_name_lookup_result(candidate: u64, observed: Result<Option<u64>, u32>) {
        let result = name_lookup_result(candidate, observed);
        let free = name_lookup_result(19u64, Ok::<Option<u64>, u32>(None));
        let occupied = name_lookup_result(19u64, Ok::<_, u32>(Some(23u64)));
        let failed = name_lookup_result(19u64, Err::<Option<u64>, _>(4u32));
        let ghost exact = match observed {
            Err(error) => result == Err(error),
            Ok(None) => result == Ok(Some(candidate)),
            Ok(Some(_)) => result == Ok(None),
        };
        assert(exact && free == Ok(Some(19)) && occupied == Ok(None) && failed == Err(4)); // checks name_lookup_result_rule with admission_names_client::linked_name_lookup_result in admission_names::lookup_failure_cannot_confirm_or_skip_the_candidate
    }

    pub fn linked_first_candidate() {
        let exact = first_candidate(NameMode::Exact);
        let allocated = first_candidate(NameMode::Allocate);
        assert(exact == NameCandidate::Requested && allocated == NameCandidate::Numbered(1)); // checks first_candidate_rule with admission_names_client::linked_first_candidate in admission_names::an_exact_name_is_asked_once_and_an_allocation_in_order
    }

    pub fn linked_name_step(candidate: u64, number: u64, failure: u32)
        requires number < u64::MAX,
    {
        let free = name_step(NameCandidate::Requested, candidate, Ok::<Option<u64>, u32>(None));
        let allocated = name_step(NameCandidate::Numbered(number), candidate, Ok::<Option<u64>, u32>(None));
        let taken = name_step(NameCandidate::Requested, candidate, Ok::<_, u32>(Some(3u64)));
        let next = name_step(NameCandidate::Numbered(number), candidate, Ok::<_, u32>(Some(3u64)));
        let last = name_step(NameCandidate::Numbered(u64::MAX), candidate, Ok::<_, u32>(Some(3u64)));
        let failed = name_step(NameCandidate::Requested, candidate, Err::<Option<u64>, _>(failure));
        let stopped = name_step(NameCandidate::Numbered(number), candidate, Err::<Option<u64>, _>(failure));
        let ghost ends = free == Ok::<NameStep<u64>, u32>(NameStep::Free(candidate)) && allocated == free
            && taken == Ok::<NameStep<u64>, u32>(NameStep::Taken) && last == Ok::<NameStep<u64>, u32>(NameStep::Exhausted)
            && failed == Err::<NameStep<u64>, u32>(failure) && stopped == failed;
        assert(ends && next == Ok::<NameStep<u64>, u32>(NameStep::Next(NameCandidate::Numbered((number + 1) as u64)))); // checks name_step_rule with admission_names_client::linked_name_step in admission_names::an_exact_name_is_asked_once_and_an_allocation_in_order
    }
}
