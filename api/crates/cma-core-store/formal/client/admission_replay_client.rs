use cma_core_store::sandbox_storage::admission_replay::rules::{
    origin_query, replay_fingerprint, unique_candidate, ReplayOrigin,
};
use vstd::prelude::*;

verus! {
    pub fn linked_origin_query(owner: &str, id: &str) {
        let trigger = origin_query(owner, ReplayOrigin::Trigger(id));
        let lifecycle = origin_query("owner-one", ReplayOrigin::Lifecycle("operation-one"));
        let manual = origin_query("owner-one", ReplayOrigin::Manual);
        let ghost exact_result =
            (&trigger matches Some(plan) && plan.owner@ == owner@ && plan.id@ == id@
                && plan.query_field@ == "origin_launch_id"@)
            && (&lifecycle matches Some(plan) && plan.owner@ == "owner-one"@
                && plan.id@ == "operation-one"@ && plan.kind@ == "lifecycle"@
                && plan.query_field@ == "origin_operation_id"@
                && plan.record_field@ == "record.origin.operation_id"@)
            && (manual is None);
        assert(exact_result); // checks origin_query_rule with admission_replay_client::linked_origin_query in admission_replay::replay_filter_keeps_owner_and_both_stored_origin_paths
    }

    pub fn linked_unique_candidate(rows: &[u32]) {
        let actual = unique_candidate(rows);
        let one = unique_candidate(&[97u32]);
        let duplicate = unique_candidate(&[97u32, 98u32]);
        let empty = unique_candidate::<u32>(&[]);
        let ghost exact_result =
            (rows@.len() == 1 ==> (actual matches Ok(Some(row)) && *row == rows@[0]))
            && (one matches Ok(Some(row)) && *row == 97)
            && (duplicate is Err) && empty == Ok(None);
        assert(exact_result); // checks unique_candidate_rule with admission_replay_client::linked_unique_candidate in admission_replay::replay_refuses_ambiguity_before_decoding
    }

    pub fn linked_replay_fingerprint(stored: &str, requested: &str, sandbox: u64) {
        let result = replay_fingerprint(stored, requested, sandbox);
        let exact = replay_fingerprint("original", "original", 27u64);
        let changed = replay_fingerprint("original", "alternat", 27u64);
        proof {
            reveal_strlit("original");
            reveal_strlit("alternat");
        }
        let ghost exact_result =
            ((result is None) <==> stored@ != requested@)
            && (result matches Some(value) ==> value == sandbox)
            && exact == Some(27) && (changed is None);
        assert(exact_result); // checks replay_fingerprint_rule with admission_replay_client::linked_replay_fingerprint in admission_replay::replay_accepts_only_the_exact_fingerprint_and_keeps_the_original_row
    }
}
