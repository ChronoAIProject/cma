#[path = "../src/auth/browser_session_retry.rs"]
mod browser_session_retry;

use browser_session_retry::may_reverify_publication;
use vstd::prelude::*;

verus! {

fn checks_publication_retry_boundaries() {
    let second_sign_in = may_reverify_publication(4, 5, false, true);
    assert(second_sign_in);
    let unchanged = may_reverify_publication(4, 4, true, true);
    assert(unchanged);
    let same_generation_replacement = may_reverify_publication(4, 4, false, true);
    assert(!same_generation_replacement);
    let earlier_generation = may_reverify_publication(4, 3, false, true);
    assert(!earlier_generation);
    let no_usable_owner_credential = may_reverify_publication(4, 5, false, false);
    assert(!no_usable_owner_credential);
}

fn main() {}

}
