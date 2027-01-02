#[path = "../../src/hosted/retained_metadata_receipt.rs"]
mod production;

use production::allows_empty_receipt;
use vstd::prelude::*;

verus! {

fn require_exact_behavior(
    method: &str, id: bool, result: bool, error: bool, parent: &str, session: &str, kind: &str,
) {
    let allowed = allows_empty_receipt(method, id, result, error, parent, session, kind);
    let ghost frame = method@ == "session/update"@ && !id && !result && !error
        && parent@ != session@ && session@ != ""@;
    let ghost admitted = kind@ == "session_info_update"@ || kind@ == "usage_update"@;
    assert(admitted ==> allowed == frame); // checks empty_receipt_rule as retained-metadata-call with require_exact_behavior in foreign_metadata_requires_every_wire_and_notification_condition
    assert(!admitted ==> !allowed); // checks empty_receipt_rule as retained-metadata-kind with require_exact_behavior in foreign_metadata_gets_empty_receipts_without_observing_the_child_goal
}

fn check_boundary_examples() {
    let decision_0 = allows_empty_receipt("session/update", false, false, false, "p", "c", "usage_update");
    assert(decision_0);
    let decision_1 = allows_empty_receipt("session/update", false, false, false, "p", "c", "session_info_update");
    assert(decision_1);
    let decision_2 = allows_empty_receipt("session/update", true, false, false, "p", "c", "usage_update");
    assert(!decision_2);
    let decision_3 = allows_empty_receipt("session/update", false, true, false, "p", "c", "usage_update");
    assert(!decision_3);
    let decision_4 = allows_empty_receipt("session/update", false, false, true, "p", "c", "usage_update");
    assert(!decision_4);
    let decision_5 = allows_empty_receipt("session/update", false, false, false, "p", "", "usage_update");
    assert(!decision_5);
    let decision_6 = allows_empty_receipt("session/update", false, false, false, "p", "p", "usage_update");
    assert(!decision_6);
    let decision_7 = allows_empty_receipt("session/update", false, false, false, "p", "c", "plan");
    assert(!decision_7);
    let decision_8 = allows_empty_receipt("session/request_permission", false, false, false, "p", "c", "usage_update");
    assert(!decision_8);
}

}
