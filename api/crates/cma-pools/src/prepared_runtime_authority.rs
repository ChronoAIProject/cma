//! Home and Runtime custody evidence for a prepared reservation.

use crate::prepared_state::WarmSandboxState;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_runtime_authority_spec.rs");

/// The native Home observation from a persisted reservation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedRuntimeHome {
    pub released: bool,
    pub receipt_present: bool,
    pub native_claim: Option<PreparedNativeClaim>,
}

/// The native claim fields relevant to runtime custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedNativeClaim {
    pub cleaned: bool,
    pub claim_present: bool,
}

// Rule — Require the owning row, exact generation and runtime and live attached native claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_runtime_authority_rule(
        state, generation, home, stored_runtime, runtime_id, result,
    ),
))]
pub fn prepared_runtime_authority(
    state: WarmSandboxState,
    generation: u64,
    home: Option<PreparedRuntimeHome>,
    stored_runtime: Option<&str>,
    runtime_id: &str,
) -> bool {
    if !state.owns_runtime() || generation != 1 {
        return false;
    }
    let Some(home) = home else {
        return false;
    };
    !home.released
        && home.receipt_present
        && matches!(
            home.native_claim,
            Some(PreparedNativeClaim {
                cleaned: false,
                claim_present: true
            })
        )
        && match stored_runtime {
            Some(stored) => stored == runtime_id,
            None => true,
        }
}

/// The persisted Home and its equality against the full queried request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedHomeEvidence {
    pub released: bool,
    pub request_matches: bool,
}

// Rule — Require owned state and an exact unreleased Home request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_home_authority_rule(state, home, result)))]
pub fn prepared_home_authority(
    state: WarmSandboxState,
    home: Option<PreparedHomeEvidence>,
) -> bool {
    state.owns_runtime()
        && matches!(
            home,
            Some(PreparedHomeEvidence {
                released: false,
                request_matches: true,
            })
        )
}
