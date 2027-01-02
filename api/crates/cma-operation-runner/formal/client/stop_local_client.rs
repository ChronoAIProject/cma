use cma_operation_runner::fenced_timeout::stop_local_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_local_stop() {
    let empty = LocalStop {
        agent_origin: Some("create"), sandbox_origin: Some("create"),
        sandbox_status: "active", worktree_status: "creating",
        workspace_profile: ("profile", 2), reserved_profile: Some(("profile", 2)),
        runtime_evidence: [false; 11], journal_markers: [false; 10],
        receipts: Some(0), cleanup_debt: Some(0),
    };
    let missing = local_stop(LocalStop { receipts: None, ..empty });
    assert(!missing); // checks local_stop_result with stop_local_client::check_local_stop in fenced_timeout::stop_local::stop_requires_an_empty_bootstrap_journal
    let exact = local_stop(empty);
    assert(exact);
    let changed = local_stop(LocalStop { reserved_profile: Some(("profile", 3)), ..empty });
    assert(!changed);
}

}
