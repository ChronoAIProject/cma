#![feature(proc_macro_hygiene)]

#[path = "../../src/failpoint.rs"]
mod rules;

use rules::{parse_point, WarmPoolPoint};
use vstd::prelude::*;

verus! {

pub fn check_point_name(point: WarmPoolPoint) {
    let name = point.as_str();
    assert(point is ClaimAfterTxn1 ==> name@ == "wp.claim.after_txn1"@);

    let hold = WarmPoolPoint::ClaimAfterTxn1.as_str();
    let promote = WarmPoolPoint::LaneBeforePromote.as_str();
    assert(hold@ == "wp.claim.after_txn1"@ && promote@ != "wp.lane.promote"@);
}

pub fn check_point_parse(name: &str) {
    let result = parse_point(name);
    assert(result == Some(WarmPoolPoint::LaneBeforePromote) ==> name@ == "wp.lane.before_promote"@);

    proof {
        reveal_strlit("wp.claim.after_txn1");
        reveal_strlit("wp.claim.after_claim_create");
        reveal_strlit("wp.adopt.before_txn2");
        reveal_strlit("wp.cleanup.before_settle");
        reveal_strlit("wp.reconcile.before_provider_write");
        reveal_strlit("wp.lane.before_promote");
        reveal_strlit("wp.lane.promote");
        reveal_strlit("wp.lane.before_promote ");
    }
    let exact = parse_point("wp.lane.before_promote");
    assert(exact == Some(WarmPoolPoint::LaneBeforePromote));
    let abbreviated = parse_point("wp.lane.promote");
    let suffix = parse_point("wp.lane.before_promote ");
    assert(abbreviated is None && suffix is None);
}

}
