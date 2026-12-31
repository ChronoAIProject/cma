#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ceilings_spec.rs");
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum CapacityKind {
    #[cfg_attr(not(verus_keep_ghost), error("registration capacity is unavailable"))]
    Registrations,
    #[cfg_attr(not(verus_keep_ghost), error("retained home capacity is unavailable"))]
    RetainedHomes,
    #[cfg_attr(not(verus_keep_ghost), error("active session capacity is unavailable"))]
    ActiveSessions,
}

impl CapacityKind {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures capacity_code(self, r)))]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Registrations => "registration_closed",
            Self::RetainedHomes => "sandbox_capacity_unavailable",
            Self::ActiveSessions => "session_capacity_unavailable",
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures capacity_guidance(self, r)))]
    pub const fn guidance(self) -> &'static str {
        match self {
            Self::Registrations => {
                "New sign-ups are temporarily closed. Existing accounts are unaffected."
            }
            Self::RetainedHomes => "Sandbox capacity is temporarily unavailable. Retry later.",
            Self::ActiveSessions => {
                "Active session capacity is temporarily unavailable. Retry later."
            }
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for CapacityKind { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for CapacityKind {}
