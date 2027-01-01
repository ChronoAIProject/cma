//! Bind a current publication to the exact certified and live Agent state.

use crate::agent_log_reader_rules::{
    publication_position_matches, publication_witness_eligible, PublicationPosition,
    PublicationResultPosition,
};

#[cfg(verus_keep_ghost)]
use crate::agent_log_reader_rules::{current_publication_position, publication_witness_owner};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("current_publication_binding_spec.rs");

/// Form the live incarnation only for an eligible witness. Read the live
/// digest only after the positions and predecessor seal match.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires current_publication_observations_ready(
        format, receipt, agent.0, incarnation, seal_matches, digest_matches,
    ),
    ensures current_publication_binding_rule(
        format, receipt, head, position, agent, incarnation, seal_matches, digest_matches, accepted,
    ),
))]
pub fn current_publication_binding<E>(
    format: i64,
    receipt: &PublicationPosition<'_>,
    head: &PublicationPosition<'_>,
    position: PublicationResultPosition,
    agent: (&str, u64, u64),
    incarnation: impl FnOnce() -> String,
    seal_matches: impl FnOnce() -> bool,
    digest_matches: impl FnOnce() -> Result<bool, E>,
) -> Result<bool, E> {
    if !publication_witness_eligible(format, receipt.agent, agent.0) {
        return Ok(false);
    }
    let incarnation = incarnation();
    if !publication_position_matches(receipt, head, position, (&incarnation, agent.1, agent.2))
        || !seal_matches()
    {
        return Ok(false);
    }
    digest_matches()
}
