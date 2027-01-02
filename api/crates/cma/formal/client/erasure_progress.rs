use cma::store::account_erasure::progress_rules::{reuse_cursor, CursorScope};
use vstd::prelude::*;

verus! {

fn stale_cohort_or_scan_restarts_saved_progress() {
    let completed = CursorScope {
        catalog_digest: "catalog",
        billing_enabled: Some(true),
        collection: None,
        indexed: None,
    };
    let old_catalog = CursorScope { catalog_digest: "old", ..completed };
    let old_billing = CursorScope { billing_enabled: Some(false), ..completed };
    let old_phase = CursorScope { collection: Some("agents"), indexed: Some(true), ..completed };
    let same = reuse_cursor(completed, completed, Some(true), true, 3, 3);
    let uncached = reuse_cursor(completed, completed, None, true, 3, 3);
    let other_contexts = reuse_cursor(completed, completed, Some(false), true, 3, 3);
    let other_subjects = reuse_cursor(completed, completed, Some(true), false, 3, 3);
    let incorrect_position = reuse_cursor(completed, completed, None, true, 4, 3);
    let stale_catalog = reuse_cursor(old_catalog, completed, None, true, 3, 3);
    let stale_billing = reuse_cursor(old_billing, completed, None, true, 3, 3);
    let stale_phase = reuse_cursor(old_phase, completed, None, true, 3, 3);
    assert(same && uncached && !other_contexts && !other_subjects && !incorrect_position && !stale_catalog && !stale_billing && !stale_phase); // checks account_cursor_scope_rule with stale_cohort_or_scan_restarts_saved_progress in store::account_erasure::progress::pre_profile_owner_guard_cursors_repeat_discovery
}

}
