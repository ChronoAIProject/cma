//! REST response decisions for Trigger publication routes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("trigger_publish_rules_spec.rs");

/// Apply public preview cache headers to successful and missing responses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures public_preview_cache_rule(status, result)))]
pub fn public_preview_cache(status: u16) -> bool {
    matches!(status, 200 | 404)
}
