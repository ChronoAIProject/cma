#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("backend_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MutationStamp<'a> {
    pub fence: u64,
    pub operation: &'a str,
    pub slot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures restart_receipt_rule(requested, observed, conversation, returned, accepted)))]
pub fn restart_receipt(
    requested: MutationStamp<'_>,
    observed: MutationStamp<'_>,
    conversation: &str,
    returned: &str,
) -> bool {
    requested.fence == observed.fence && requested.operation == observed.operation
        && requested.slot == observed.slot && conversation == returned
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures stop_receipt_rule(requested, observed, live, accepted)))]
pub fn stop_receipt(requested: MutationStamp<'_>, observed: MutationStamp<'_>, live: u32) -> bool {
    requested.fence == observed.fence && requested.operation == observed.operation
        && requested.slot == observed.slot && live == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures scoped_home_routes_missing_rule(configured, scoped, missing)))]
pub fn scoped_home_routes_missing(configured: bool, scoped: bool) -> bool {
    !configured && scoped
}

#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures funded_deadline_rule(funded, deadline)))]
pub fn funded_deadline(funded: Option<u64>) -> bool {
    funded.is_some()
}
