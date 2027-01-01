//! Join retained row evidence before authorizing Sandbox custody changes.

use crate::turn_timeout_purge::rules::decoded_row_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_custody_validation_spec.rs");

/// Evaluate the Agent's timeout only after the decoded row is bound to the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires purge_observation_ready(sandbox, observed, has_timeout, blocks_purge),
    ensures decoded_agent_purge_rule(sandbox, observed, has_timeout, blocks_purge, allowed),
))]
pub fn allows_decoded_agent_purge(
    sandbox: &str,
    observed: &str,
    has_timeout: bool,
    blocks_purge: impl FnOnce() -> bool,
) -> bool {
    decoded_row_matches(sandbox, observed, has_timeout) && !blocks_purge()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveCredentialCheck {
    SourceIdentity,
    AuthorityIdentity,
    SourceMaterial,
    Connection,
    NextAuthority,
}

/// Validate retained credential custody in the original refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires revive_observations_ready(stored, expected, check),
    ensures retained_revive_credential_rule(stored, expected, check, allowed),
))]
pub fn allows_retained_revive_credential(
    stored: (&str, &str),
    expected: (&str, &str),
    check: impl Fn(ReviveCredentialCheck) -> bool,
) -> bool {
    stored.0 == expected.0
        && stored.1 == expected.1
        && check(ReviveCredentialCheck::SourceIdentity)
        && check(ReviveCredentialCheck::AuthorityIdentity)
        && check(ReviveCredentialCheck::SourceMaterial)
        && check(ReviveCredentialCheck::Connection)
        && check(ReviveCredentialCheck::NextAuthority)
}
