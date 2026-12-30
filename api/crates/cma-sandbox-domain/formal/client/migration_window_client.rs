use cma_sandbox_domain::migration_window::migration_window_is_current;
use vstd::prelude::*;

verus! {

pub fn check_migration_window(issued: i64, expires: i64, now: i64) {
    let accepted = migration_window_is_current(issued, expires, now);
    assert(accepted ==> issued <= now <= expires && expires as int - issued as int <= 30_000); // checks migration_window_rule with migration_window_client::check_migration_window in migration_window::migration_window_uses_the_supplied_instant_and_exact_width
    let at_start = migration_window_is_current(0, 30_000, 0);
    let at_end = migration_window_is_current(0, 30_000, 30_000);
    let too_wide = migration_window_is_current(0, 30_001, 0);
    let future = migration_window_is_current(10, 11, 9);
    let stale = migration_window_is_current(10, 11, 12);
    assert(at_start && at_end && !too_wide && !future && !stale);
}

}
