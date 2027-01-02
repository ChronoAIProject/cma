use cma_sandbox_domain::retirement_archive_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_retirement_archive_pending() {
    let absent = retirement_archive_pending::<u64>(None);
    let held = retirement_archive_pending::<u64>(Some(None));
    let verified = retirement_archive_pending(Some(Some(7u64)));
    assert(!absent && held && !verified); // checks retirement_archive_pending_result with retirement_archive_rules_client::check_retirement_archive_pending in retirement_archive_rules::only_present_unverified_archive_holds_the_sandbox
}

}
