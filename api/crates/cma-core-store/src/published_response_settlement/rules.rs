#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Followup<R, C> {
    None,
    Read(R),
    Settle(C),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Evidence<R, C> {
    TurnStart(Option<R>),
    Source(Option<(bool, C)>),
}

// Rule — Only the originating command can be read and only an eligible source can settle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_followup_rule(evidence, result)))]
pub fn followup<R, C>(evidence: Evidence<R, C>) -> Followup<R, C> {
    match evidence {
        Evidence::TurnStart(Some(origin)) => Followup::Read(origin),
        Evidence::Source(Some((true, command))) => Followup::Settle(command),
        _ => Followup::None,
    }
}
