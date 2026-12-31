//! Decide ACP write and retirement from the original bridge observations.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_write_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
pub const LANE_CONVERSATION: u8 = 0x02;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpWriteRoute {
    Retired,
    Admitted,
    Legacy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acp_write_route_rule(retired, admitted, result)))]
pub fn acp_write_route<Policy>(retired: bool, admitted: Option<&Policy>) -> AcpWriteRoute {
    if retired {
        AcpWriteRoute::Retired
    } else if admitted.is_some() {
        AcpWriteRoute::Admitted
    } else {
        AcpWriteRoute::Legacy
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_acp_frame_capacity_rule(length, result)))]
pub fn legacy_acp_frame_capacity(length: usize) -> Option<usize> {
    if length <= MAX_FRAME_BYTES {
        Some(length + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_acp_retirement_rule(previously_retired, result)))]
pub fn first_acp_retirement(previously_retired: bool) -> bool {
    !previously_retired
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_acp_prompt_rule(prompt, result)))]
pub fn retired_acp_prompt(prompt: bool) -> RetiredAcpWrite {
    if prompt {
        RetiredAcpWrite::PromptNotWritten
    } else {
        RetiredAcpWrite::Unavailable
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetiredAcpWrite {
    PromptNotWritten,
    Unavailable,
}
