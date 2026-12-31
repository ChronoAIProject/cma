use super::super::rules::certificate_digest_matches;
use crate::agent_log_reader_rules::{prepared_active_proof, PreparedActiveProof};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Only an absent certificate needs publication. A retained one must match the scan.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    active_certificate_prepared_leaves_rule(retained, scanned, action),
))]
pub fn prepared_leaves(retained: Option<(bool, &[u8])>, scanned: &[u8]) -> PreparedActiveProof {
    let matches = match retained {
        None => None,
        Some((generic, bytes)) => Some(certificate_digest_matches(generic, bytes, scanned)),
    };
    prepared_active_proof(matches)
}
