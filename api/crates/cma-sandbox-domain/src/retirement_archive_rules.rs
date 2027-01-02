//! Whether an existing permanent retirement archive requirement still holds a Sandbox.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_archive_rules_spec.rs");

// Rule — Only a present archive requirement without its verification receipt holds the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(pending => ensures retirement_archive_pending_result(archive, pending)))]
pub fn retirement_archive_pending<T>(archive: Option<Option<T>>) -> bool {
    matches!(archive, Some(None))
}
