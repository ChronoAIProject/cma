//! Qualify the source of a credit Interrupt before checking terminal evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_terminal_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreditSourceCustody<'a> {
    pub payer: &'a str,
    pub sandbox: &'a str,
    pub agent_created_at: &'a str,
}

// Rule — Terminal evidence can refer only to a terminal response dispatched in the original generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_source_dispatch_rule(terminal, dispatch_generation, expected_generation, accepted)))]
pub fn credit_source_dispatch_matches(
    terminal: bool,
    dispatch_generation: Option<u64>,
    expected_generation: u64,
) -> bool {
    terminal && dispatch_generation == Some(expected_generation)
}

// Rule — Terminal evidence must name the original Agent birth, payer and Sandbox, with its source turn closed.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_source_custody_rule(expected, actual, source_turn, active_turn, accepted)))]
pub fn credit_source_custody_matches(
    expected: CreditSourceCustody<'_>,
    actual: CreditSourceCustody<'_>,
    source_turn: u64,
    active_turn: Option<u64>,
) -> bool {
    expected.payer == actual.payer
        && expected.sandbox == actual.sandbox
        && expected.agent_created_at == actual.agent_created_at
        && active_turn != Some(source_turn)
}
