//! Check each observation of the owner's renewable Sandbox credential.

use crate::rules::browser_expiry_is_live;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_prerequisite_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SandboxAuthCheckpoint<'a> {
    Mode {
        provider: bool,
    },
    Subject {
        expected: &'a str,
        stored: Option<&'a str>,
    },
    BeforeRefresh {
        renewable: bool,
    },
    AfterRefresh {
        renewable: bool,
    },
    /// Whether the access token has text, or absence when no token is stored.
    AccessToken(Option<bool>),
    AccessLifetime(Option<u128>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SandboxAuthRefusal {
    SetupRequired,
    Unavailable,
}

// Rule — Legacy renewal requires a present token with text.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_renewal_available_result(observed, result),
))]
pub fn legacy_renewal_available(observed: Option<bool>) -> bool {
    observed == Some(true)
}

/// Admit only the observed provider, owner and renewable credential at each stage.
// Rule — Refuse missing renewal authority before checking refreshed access, and require strictly live access.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures sandbox_auth_checkpoint_result(observed, result),
))]
pub fn sandbox_auth_checkpoint(
    observed: SandboxAuthCheckpoint<'_>,
) -> Result<(), SandboxAuthRefusal> {
    use SandboxAuthCheckpoint::*;
    use SandboxAuthRefusal::{SetupRequired, Unavailable};

    match observed {
        Mode { provider } => {
            if provider {
                Ok(())
            } else {
                Err(Unavailable)
            }
        }
        Subject { expected, stored } => match stored {
            None => Err(SetupRequired),
            Some(owner) if expected == owner => Ok(()),
            Some(_) => Err(Unavailable),
        },
        BeforeRefresh { renewable } | AfterRefresh { renewable } => {
            if renewable {
                Ok(())
            } else {
                Err(SetupRequired)
            }
        }
        AccessToken(access) => match access {
            None => Err(Unavailable),
            Some(true) => Ok(()),
            Some(false) => Err(Unavailable),
        },
        AccessLifetime(remaining) => {
            if browser_expiry_is_live(remaining) {
                Ok(())
            } else {
                Err(Unavailable)
            }
        }
    }
}
