//! A command worker's request for a bounded claim.

use cma_types::{nonblank, seconds_from_rfc3339, AgentId};

use crate::command_ledger_error::CommandLedgerError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_claim_request_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_COMMAND_LEASE_SECONDS: u64 = 60;

#[derive(Debug, Clone)]
pub struct CommandClaimRequest {
    pub agent_id: AgentId,
    pub holder: String,
    pub now: String,
    pub expires_at: String,
}

impl CommandClaimRequest {
    // formal: core — Parse both supplied timestamps in order and check the actual holder and duration. | command_claim_request::check_command_claim
    pub fn validate(&self) -> Result<(), CommandLedgerError> {
        let start = seconds_from_rfc3339(&self.now);
        let end = seconds_from_rfc3339(&self.expires_at);
        check_command_claim(&self.holder, start, end)
    }
}

// Rule — Require a nonblank holder of at most 256 UTF-8 bytes with no controls and a lease of one to sixty seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_claim_request_result(holder, start, end, result)))]
#[allow(clippy::needless_as_bytes)]
pub fn check_command_claim(
    holder: &str,
    start: Option<u64>,
    end: Option<u64>,
) -> Result<(), CommandLedgerError> {
    let duration = match (start, end) {
        (Some(start), Some(end)) => end.checked_sub(start),
        _ => None,
    };
    if nonblank(holder)
        && holder.as_bytes().len() <= 256
        && !holder.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control ==
                ((c as u32) < 32 || 127 <= (c as u32) < 160)))]
            |c: char| matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
        && matches!(duration, Some(seconds) if (1..=MAX_COMMAND_LEASE_SECONDS).contains(&seconds))
    {
        Ok(())
    } else {
        Err(CommandLedgerError::Invalid)
    }
}
