use cma_operation_runner::fenced_timeout::stop_local_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_local_stop() {
    proof {
        reveal_strlit("paused");
        reveal_strlit("active");
        reveal_strlit("provisioning");
        reveal_strlit("ready");
        reveal_strlit("creating");
        reveal_strlit("failed");
    }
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
    let no_origin = local_stop(LocalStop { agent_origin: None, ..empty });
    assert(!no_origin);
    let no_parent = local_stop(LocalStop { sandbox_origin: None, ..empty });
    assert(!no_parent);
    let wrong_sandbox = local_stop(LocalStop { sandbox_status: "paused", ..empty });
    assert(!wrong_sandbox);
    let wrong_worktree = local_stop(LocalStop { worktree_status: "ready", ..empty });
    assert(!wrong_worktree);
    let debt = local_stop(LocalStop { cleanup_debt: Some(1), ..empty });
    assert(!debt);
    let busy = LocalStop { runtime_evidence: [true; 11], ..empty };
    let effect = local_stop(busy);
    assert(busy.runtime_evidence@[0]);
    assert(!effect);
    let marked = LocalStop { journal_markers: [true; 10], ..empty };
    let journal = local_stop(marked);
    assert(marked.journal_markers@[9]);
    assert(!journal);
}

}
