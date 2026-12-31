use cma_core_store::sandbox_transactions::recovery_pause_rules::{
    integer, literal_needs_integer, pause_follows_update, successor_terms, LiteralKind, UpdateWrite,
};
#[cfg(verus_keep_ghost)]
use cma_core_store::sandbox_transactions::recovery_pause_rules::{all_hold, named_kind, SuccessorRow};
use vstd::prelude::*;

verus! {
    spec fn row(fence: int, admitted: Option<int>, fence_kind: Seq<char>, status: Seq<char>, pause: u64) -> SuccessorRow<u64> {
        SuccessorRow {
            kind: |field: Seq<char>| if field == "op_lease.op_fence"@ { fence_kind }
                else if field == "op_lease.admitted_fence"@ { if admitted is Some { "long"@ } else { "missing"@ } }
                else if field == "op_image_update_result.recovery_pause.notice"@ { "null"@ } else { "object"@ },
            fence, admitted, status, pause,
        }
    }

    proof fn names()
        ensures
            "op_lease"@ != "op_lease.op_fence"@ && "op_lease"@ != "op_lease.admitted_fence"@,
            "op_lease"@ != "op_image_update_result.recovery_pause.notice"@ && "op_lease.admitted_fence"@ != "op_lease.op_fence"@,
            "op_image_update_result.recovery_pause"@ != "op_lease.op_fence"@ && "op_image_update_result.recovery_pause"@ != "op_lease.admitted_fence"@,
            "op_image_update_result.recovery_pause"@ != "op_image_update_result.recovery_pause.notice"@,
            "op_image_update_result.recovery_pause.notice"@ != "op_lease.op_fence"@ && "op_image_update_result.recovery_pause.notice"@ != "op_lease.admitted_fence"@,
            "double"@ != "int"@ && "double"@ != "long"@ && "failed"@ != "pausing"@ && "failed"@ != "paused"@ && "failed"@ != "active"@,
            "missing"@ != "int"@ && "missing"@ != "long"@,
    {
        reveal_strlit("op_lease"); reveal_strlit("op_lease.op_fence"); reveal_strlit("op_lease.admitted_fence");
        reveal_strlit("op_image_update_result.recovery_pause"); reveal_strlit("op_image_update_result.recovery_pause.notice");
        reveal_strlit("double"); reveal_strlit("int"); reveal_strlit("long"); reveal_strlit("missing");
        reveal_strlit("failed"); reveal_strlit("pausing"); reveal_strlit("paused"); reveal_strlit("active");
        assert("failed"@.len() != "pausing"@.len()); assert("failed"@[0] == 'f' && "paused"@[0] == 'p' && "active"@[0] == 'a');
    }

    pub fn only_a_stored_integer_equals_a_fence() {
        let fence = literal_needs_integer(LiteralKind::Int64);
        let text = literal_needs_integer(LiteralKind::String);
        let flag = literal_needs_integer(LiteralKind::Boolean);
        let record = literal_needs_integer(LiteralKind::Document);
        assert(fence && !text && !flag && !record); // checks literal_integer_rule with recovery_pause_client::only_a_stored_integer_equals_a_fence in sandbox_recovery_pause::only_a_stored_integer_equals_a_fence
    }

    pub fn a_later_holder_still_continues_the_update(pause: u64, other: u64)
        requires pause != other,
    {
        let named = successor_terms(8, Some(pause));
        let any = successor_terms(8, None::<u64>);
        proof { names(); }
        let ghost first = all_hold(named@, row(8, None, "long"@, "pausing"@, pause));
        let ghost later = all_hold(named@, row(11, Some(8), "int"@, "active"@, pause));
        let ghost foreign = all_hold(named@, row(11, Some(9), "long"@, "active"@, pause)) || all_hold(named@, row(9, None, "long"@, "paused"@, pause));
        let ghost double = all_hold(named@, row(8, None, "double"@, "paused"@, pause)) || all_hold(any@, row(8, None, "double"@, "paused"@, pause));
        let ghost failed = all_hold(named@, row(8, None, "long"@, "failed"@, pause)) || all_hold(any@, row(8, None, "long"@, "failed"@, pause));
        let ghost notice = all_hold(named@, row(8, None, "long"@, "paused"@, other));
        let ghost unnamed = all_hold(any@, row(8, None, "long"@, "paused"@, other));
        assert(first && later && !foreign && !double && !failed && !notice && unnamed); // checks successor_terms_rule with recovery_pause_client::a_later_holder_still_continues_the_update in sandbox_recovery_pause::a_later_holder_still_continues_the_update
    }

    pub fn a_fence_is_stored_as_an_integer() {
        let held = integer(false);
        let admitted = integer(true);
        proof { names(); }
        assert(named_kind(held@, "int"@) && named_kind(held@, "long"@) && !named_kind(held@, "missing"@) && !named_kind(held@, "double"@) && named_kind(admitted@, "missing"@)); // checks stored_fence_kinds_rule with recovery_pause_client::a_fence_is_stored_as_an_integer in sandbox_recovery_pause::a_later_holder_still_continues_the_update
    }

    pub fn a_pause_follows_only_its_own_update(resource_id: &str, other: &str)
        requires resource_id@ != other@,
    {
        let stored = |result: &u64| -> (stored: bool) ensures stored == (*result < 4) { *result < 4 };
        let own = UpdateWrite { resource_id, fence: 7 };
        let exact = pause_follows_update(&own, &UpdateWrite { resource_id, fence: 7 }, &[1u64, 3], stored);
        let foreign = pause_follows_update(&own, &UpdateWrite { resource_id: other, fence: 7 }, &[1u64, 3], stored);
        let later = pause_follows_update(&own, &UpdateWrite { resource_id, fence: 8 }, &[1u64, 3], stored);
        let results: [u64; 2] = [1, 5];
        assert(results[1] == 5);
        let different = pause_follows_update(&own, &UpdateWrite { resource_id, fence: 7 }, &results, stored);
        let empty: [u64; 0] = [];
        let unnamed = pause_follows_update(&own, &UpdateWrite { resource_id, fence: 7 }, &empty, stored);
        assert(exact && !foreign && !later && !different && !unnamed); // checks pause_follows_rule with recovery_pause_client::a_pause_follows_only_its_own_update in sandbox_recovery_pause::a_pause_follows_only_its_own_update
    }
}
