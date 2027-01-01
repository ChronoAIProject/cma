use cma_core_store::sandbox_transactions::recovery_pause_rules::{
    handoff_results, integer, literal_needs_integer, pause_follows_update, successor_terms, LiteralKind, UpdateWrite,
};
use cma_core_store::sandbox_transactions::recovery_pause_rules::{all_hold, answered, handoff_result, named_kind, one_answer, SuccessorRow};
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

    pub fn a_pause_names_every_result_of_its_update() {
        let plain = handoff_results(false);
        let back = handoff_results(true);
        proof { results(); }
        assert(named_kind(plain@, "target_deadline_at_ms"@) && named_kind(plain@, "runtime_id"@) && named_kind(plain@, "recovery_pause"@) && !named_kind(plain@, "recovery_rollback_proof"@) && !named_kind(plain@, "request_id"@) && named_kind(back@, "recovery_rollback_cause"@) && named_kind(back@, "recovery_rollback_proof"@)); // checks handoff_results_rule with recovery_pause_client::a_pause_names_every_result_of_its_update in sandbox_recovery_pause::a_pause_binds_every_result_of_its_update
    }

    proof fn results()
        ensures
            !handoff_result(false, "recovery_rollback_proof"@), !handoff_result(false, "request_id"@),
    {
        reveal_strlit("recovery_rollback_proof"); reveal_strlit("request_id");
        reveal_strlit("operation_id"); reveal_strlit("origin_fence"); reveal_strlit("write_fence"); reveal_strlit("owner_epoch");
        reveal_strlit("target_deadline_at_ms"); reveal_strlit("generation"); reveal_strlit("runtime_id"); reveal_strlit("boot_id");
        reveal_strlit("dispatch_sha256"); reveal_strlit("receipt_sha256"); reveal_strlit("rollback"); reveal_strlit("recovery_pause");
        assert("request_id"@[0] == 'r' && "request_id"@[2] == 'q' && "generation"@[0] == 'g' && "runtime_id"@[1] == 'u');
    }

    /// The comparison is any function that gives each result one answer.
    pub fn a_pause_follows_only_its_own_update<F: Copy + Fn(&'static str) -> bool>(resource_id: &str, other: &str, rolled_back: bool, stored: F, all: F)
        requires
            resource_id@ != other@, one_answer(stored), one_answer(all),
            forall|field: &'static str| stored.requires((field,)), forall|field: &'static str| all.requires((field,)),
            forall|name: Seq<char>| handoff_result(rolled_back, name) ==> !answered(all, name, false),
    {
        let own = UpdateWrite { resource_id, fence: 7 };
        let judged = pause_follows_update(&own, &UpdateWrite { resource_id, fence: 7 }, rolled_back, stored);
        let exact = pause_follows_update(&own, &UpdateWrite { resource_id, fence: 7 }, rolled_back, all);
        let foreign = pause_follows_update(&own, &UpdateWrite { resource_id: other, fence: 7 }, rolled_back, all);
        let later = pause_follows_update(&own, &UpdateWrite { resource_id, fence: 8 }, rolled_back, all);
        let ghost different = exists|name: Seq<char>| #[trigger] handoff_result(rolled_back, name) && answered(stored, name, false);
        assert((judged <==> !different) && exact && !foreign && !later); // checks pause_follows_rule with recovery_pause_client::a_pause_follows_only_its_own_update in sandbox_recovery_pause::a_pause_follows_only_its_own_update
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::recovery_pause_rules::*;

    /// The same inputs have one answer.
    proof fn pause_follows_update_has_one_answer<Call3: Fn(&'static str) -> bool>(
        prepared: &UpdateWrite<'_>, named: &UpdateWrite<'_>, rolled_back: bool, stored: Call3, one: bool, other: bool,
    )
        requires
            forall|field: &'static str| stored.requires((field,)), one_answer(stored),
            pause_follows_rule(prepared, named, rolled_back, stored, one),
            pause_follows_rule(prepared, named, rolled_back, stored, other),
        ensures
            one == other,
    {
    }
}
