#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct HeldPreparation<'a> {
    pub command_id: &'a str,
    pub revision: i64,
    pub queued: bool,
    pub authority: PreparationAuthority<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparationAuthority<'a> {
    Unreserved,
    LiveAttempt(&'a str),
}

/// Bind the original queued revision to either a live holder or an unreserved row.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures held_preparation_rule(command_id, attempt, held)))]
pub fn held_preparation<'a>(command_id: &'a str, attempt: Option<&'a str>) -> HeldPreparation<'a> {
    HeldPreparation {
        command_id,
        revision: 1,
        queued: true,
        authority: match attempt {
            Some(holder) => PreparationAuthority::LiveAttempt(holder),
            None => PreparationAuthority::Unreserved,
        },
    }
}
