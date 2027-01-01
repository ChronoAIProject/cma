use cma_core_store::agent_worker_transaction::startup_custody::rules::{
    postimage_still_live, Postimage, StoredEpoch,
};
use vstd::prelude::*;

verus! {

fn equal(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn only_the_exact_live_postimage_confirms_the_write() {
    let held = Postimage {
        agent: "agent", owner: "owner", sandbox: "sandbox",
        workspace: "workspace", worktree: "worktree", epoch: StoredEpoch::Null, lease: &1u8,
    };
    let exact = postimage_still_live(&held, &held, "starting", Some((8, 7)), equal);
    let expired = postimage_still_live(&held, &held, "starting", Some((8, 8)), equal);
    let ready = postimage_still_live(&held, &held, "ready", Some((8, 7)), equal);
    let lease = Postimage { lease: &2u8, ..held };
    let tree = Postimage { worktree: "other", ..held };
    let epoch = Postimage { epoch: StoredEpoch::Absent, ..held };
    let wrong_lease = postimage_still_live(&lease, &held, "starting", Some((8, 7)), equal);
    let other_tree = postimage_still_live(&tree, &held, "starting", Some((8, 7)), equal);
    let missing_epoch = postimage_still_live(&epoch, &held, "starting", Some((8, 7)), equal);
    proof {
        reveal_strlit("starting"); reveal_strlit("ready"); reveal_strlit("other"); reveal_strlit("worktree");
    }
    assert(exact && !expired && !ready && !wrong_lease && !other_tree && !missing_epoch); // checks startup_postimage_rule with startup_postimage_client::only_the_exact_live_postimage_confirms_the_write in startup_custody::commit_readback_checks_every_observed_field
}

}
