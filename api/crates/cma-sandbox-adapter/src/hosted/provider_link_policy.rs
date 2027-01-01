use super::attachment_order_policy::AttachmentDomain;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_link_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkStamp {
    pub runtime_epoch: u64,
    pub slot_epoch: u64,
    pub attachment: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures link_stamp_match_rule(current, expected, matches)))]
pub fn link_stamp_matches(current: LinkStamp, expected: LinkStamp) -> bool {
    current.runtime_epoch == expected.runtime_epoch
        && current.slot_epoch == expected.slot_epoch
        && (current.attachment.is_none() || current.attachment == expected.attachment)
}

#[cfg_attr(verus_keep_ghost, verus_spec(older => ensures mutation_link_precedes_rule(domain, fence, origin, older)))]
pub fn mutation_link_precedes(domain: Option<AttachmentDomain>, fence: u64, origin: u64) -> bool {
    matches!(domain, Some(AttachmentDomain::Agent)) && fence < origin
}
