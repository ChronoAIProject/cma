//! Match the actual owner, bound Sandbox and operation of a pending open notice.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("open_notice_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_notice_identity_rule(expected, observed, result)))]
pub fn open_notice_identity_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}
