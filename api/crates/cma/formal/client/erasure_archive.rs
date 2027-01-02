use cma::store::account_erasure::sandbox_claims::archive::{archive_read_holds, needs_legacy_lifecycle};
use vstd::prelude::*;

verus! {
fn a_retained_lifecycle_survives_legacy_normalization() {
    let present = needs_legacy_lifecycle(true);
    let absent = needs_legacy_lifecycle(false);
    assert(!present && absent); // checks erasure_legacy_lifecycle_rule with a_retained_lifecycle_survives_legacy_normalization in store::account_erasure::sandbox_claims::archive_tests::only_missing_lifecycle_is_normalized
}

fn only_a_successful_free_archive_clears_the_hold() {
    let pending = archive_read_holds::<u8>(Ok(true));
    let free = archive_read_holds::<u8>(Ok(false));
    let unreadable = archive_read_holds(Err(17u8));
    assert(pending && !free && unreadable); // checks erasure_archive_read_rule with only_a_successful_free_archive_clears_the_hold in store::account_erasure::sandbox_claims::archive_tests::unreadable_archive_holds
}
}
