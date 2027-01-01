use cma_sandbox_adapter::hosted_backend_policy::*;
use vstd::prelude::*;

verus! {
pub fn check_restart_receipt() {
    let same = restart_receipt(MutationStamp { fence: 7, operation: "operation", slot: "agent" },
        MutationStamp { fence: 7, operation: "operation", slot: "agent" }, "c", "c");
    let foreign = restart_receipt(MutationStamp { fence: 7, operation: "operation", slot: "agent" },
        MutationStamp { fence: 7, operation: "operation", slot: "agent" }, "c", "other");
    assert(same && !foreign); // checks restart_receipt_rule with check_restart_receipt in backend_policy::restart_and_stop_require_exact_evidence
}
pub fn check_stop_receipt() {
    let exact = stop_receipt(MutationStamp { fence: 7, operation: "write", slot: "agent" },
        MutationStamp { fence: 7, operation: "write", slot: "agent" }, 0);
    let live = stop_receipt(MutationStamp { fence: 7, operation: "write", slot: "agent" },
        MutationStamp { fence: 7, operation: "write", slot: "agent" }, 1);
    assert(exact && !live); // checks stop_receipt_rule with check_stop_receipt in backend_policy::restart_and_stop_require_exact_evidence
}
pub fn check_scoped_home_routes_missing() {
    let scoped = scoped_home_routes_missing(false, true);
    let legacy = scoped_home_routes_missing(false, false);
    assert(scoped && !legacy); // checks scoped_home_routes_missing_rule with check_scoped_home_routes_missing in backend_policy::configured_routes_and_deadline_preserve_presence
}
pub fn check_funded_deadline() {
    let present = funded_deadline(Some(0));
    let absent = funded_deadline(None);
    assert(present && !absent); // checks funded_deadline_rule with check_funded_deadline in backend_policy::configured_routes_and_deadline_preserve_presence
}
}
