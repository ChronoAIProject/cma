use cma_sandbox_adapter::hosted_open_notice::open_notice_identity_matches;
use vstd::prelude::*;

verus! {

fn check_open_notice_identity(expected: &str, observed: &str) {
    let actual = open_notice_identity_matches(expected, observed);
    assert(actual ==> expected@ == observed@); // checks open_notice_identity_rule with check_open_notice_identity in hosted_open_notice::open_notice_identity_requires_exact_original_text
    assert(expected@ == observed@ ==> actual);
    let exact = open_notice_identity_matches("slot-1", "slot-1");
    let wrong = open_notice_identity_matches("slot-1", "slot-2");
    proof {
        reveal_strlit("slot-1");
        reveal_strlit("slot-2");
    }
    assert(exact && !wrong);
}

}
