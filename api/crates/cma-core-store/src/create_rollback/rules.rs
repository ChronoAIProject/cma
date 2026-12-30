#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A compact Home receipt can reuse the attachment receipt only for the same volume.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures compact_home_receipt_rule(compact, attachment, matches)))]
pub fn compact_home_receipt_matches(compact: &str, attachment: &str) -> bool {
    compact == attachment
}
