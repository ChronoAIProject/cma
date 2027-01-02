use cma_runtime_wire::runtime_bootstrap::{reopen_batch_receipt, ReopenOutcome};
use vstd::prelude::*;

verus! {

pub fn check_reopen_batch_receipt() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("first");
        reveal_strlit("second");
        reveal_strlit("op");
        reveal_strlit("other");
        assert("a"@[0] != "b"@[0]);
        assert("first"@[0] != "second"@[0]);
        assert("op"@.len() != "other"@.len());
    }
    let request = (7u64, "op");
    let slots = [("a", "first"), ("b", "second")];
    let outcomes = [ReopenOutcome::Reopened("a", "first"), ReopenOutcome::AgentFault("b")];
    let accepted = reopen_batch_receipt(request, request, &slots, &outcomes);
    let empty = reopen_batch_receipt(request, request, &[], &[]);
    let wrong_fence = reopen_batch_receipt(request, (8, "op"), &slots, &outcomes);
    let wrong_op = reopen_batch_receipt(request, (7, "other"), &slots, &outcomes);
    let missing = reopen_batch_receipt(request, request, &slots, &[ReopenOutcome::Reopened("a", "first")]);
    let extra = reopen_batch_receipt(request, request, &[], &outcomes);
    let duplicate = reopen_batch_receipt(request, request, &[("a", "first"), ("a", "second")],
        &[ReopenOutcome::Reopened("a", "first"), ReopenOutcome::AgentFault("a")]);
    let reordered = reopen_batch_receipt(request, request, &slots,
        &[ReopenOutcome::AgentFault("b"), ReopenOutcome::Reopened("a", "first")]);
    let wrong_conversation = reopen_batch_receipt(request, request, &slots,
        &[ReopenOutcome::Reopened("a", "second"), ReopenOutcome::AgentFault("b")]);
    let wrong_fault = reopen_batch_receipt(request, request, &slots,
        &[ReopenOutcome::Reopened("a", "first"), ReopenOutcome::AgentFault("a")]);
    proof {
        assert forall |i: int| 0 <= i < slots@.len()
            implies cma_runtime_wire::runtime_bootstrap::reopen_outcome_matches(#[trigger] slots@[i], outcomes@[i]) by {
            assert(i == 0 || i == 1);
        }
        assert forall |i: int, j: int| #![trigger slots@[i], slots@[j]]
            0 <= i < j < slots@.len() implies slots@[i].0@ != slots@[j].0@ by {
            assert(i == 0 && j == 1);
        }
    }
    let ghost header = accepted && empty && !wrong_fence && !wrong_op && !missing && !extra;
    let ghost rows = !duplicate && !reordered && !wrong_conversation && !wrong_fault;
    assert(header && rows); // checks reopen_batch_receipt_result with check_reopen_batch_receipt in v4::reopen_receipt_binds_every_ordered_slot_and_conversation
}

}
