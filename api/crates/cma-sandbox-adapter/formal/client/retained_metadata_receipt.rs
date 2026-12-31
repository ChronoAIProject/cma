use cma_sandbox_adapter::retained_metadata_receipt::{allows_empty_receipt, retained_metadata_kind_allowed};
use vstd::prelude::*;

verus! {

fn require_exact_behavior(
    method: &str, id: bool, result: bool, error: bool, parent: &str, session: &str, kind: &str,
) {
    let allowed = allows_empty_receipt(method, id, result, error, parent, session, kind);
    assert(allowed <==> (method@ == "session/update"@ && !id && !result && !error // checks empty_receipt_rule with require_exact_behavior in retained_metadata_receipt::foreign_metadata_receipt_requires_every_original_condition
        && parent@ != session@ && session@ != ""@
        && (kind@ == "session_info_update"@ || kind@ == "usage_update"@)));
}

fn check_boundary_examples() {
    proof {
        reveal_strlit("session/update"); reveal_strlit("session/request_permission");
        reveal_strlit("p"); reveal_strlit("c"); reveal_strlit("");
        reveal_strlit("usage_update"); reveal_strlit("session_info_update"); reveal_strlit("plan");
    }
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


fn check_retained_metadata_kind(kind: &str) {
    let accepted = retained_metadata_kind_allowed(kind);
    assert(!accepted == (kind@ != "session_info_update"@ && kind@ != "usage_update"@)); // checks retained_metadata_kind_rule with check_retained_metadata_kind in retained_metadata_receipt::raw_retained_metadata_kind
    proof { reveal_strlit("session_info_update"); reveal_strlit("usage_update"); reveal_strlit("plan"); }
    let info = retained_metadata_kind_allowed("session_info_update");
    let usage = retained_metadata_kind_allowed("usage_update");
    let plan = retained_metadata_kind_allowed("plan");
    assert(info && usage && !plan);
}

}
