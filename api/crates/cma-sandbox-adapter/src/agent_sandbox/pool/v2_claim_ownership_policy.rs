//! Decide whether the observed member has a contradictory Claim controller.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("v2_claim_ownership_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures v2_foreign_claim_controller_rule(api_version, original_uid, owners@, result)))]
pub fn v2_has_foreign_claim_controller(
    api_version: &str,
    original_uid: &str,
    owners: &[(&str, &str, &str, Option<bool>)],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners@.len(),
            v2_no_foreign_controller_prefix(api_version, original_uid, owners@, index as int),
        decreases owners@.len() - index,
    ))]
    while index < owners.len() {
        let (api, kind, uid, controller) = owners[index];
        if api == api_version
            && kind == "SandboxClaim"
            && controller == Some(true)
            && !uid.is_empty()
            && uid != original_uid
        {
            return true;
        }
        index += 1;
    }
    false
}
