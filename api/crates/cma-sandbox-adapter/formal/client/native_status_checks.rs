use cma_sandbox_adapter::native_status::*;
use vstd::prelude::*;

verus! {

pub fn checks_lease_and_client() {
    let free = native_status_reuse_allowed(false, false, true);
    let owned = native_status_reuse_allowed(true, false, true);
    let direct = native_status_reuse_allowed(false, true, true);
    let other_client = native_status_reuse_allowed(false, false, false);
    assert(free && !owned && !direct && !other_client); // checks native_status_reuse_rule with native_status_checks::checks_lease_and_client in native_status::reuse_keeps_owner_and_request_identity
}

pub fn checks_both_identity_coordinates() {
    let matched = native_status_identity_bound(Some("sandbox"), Some("digest"), "sandbox", "digest");
    let wrong_id = native_status_identity_bound(Some("other"), Some("digest"), "sandbox", "digest");
    let wrong_digest = native_status_identity_bound(Some("sandbox"), Some("other"), "sandbox", "digest");
    let missing_digest = native_status_identity_bound(Some("sandbox"), None, "sandbox", "digest");
    proof { reveal_strlit("sandbox"); reveal_strlit("digest"); reveal_strlit("other"); }
    assert(matched && !wrong_id && !wrong_digest && !missing_digest); // checks native_status_identity_rule with native_status_checks::checks_both_identity_coordinates in native_status::reuse_keeps_owner_and_request_identity
}

}
