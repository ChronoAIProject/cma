use cma_types::ServiceId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_prerequisite_error_spec.rs");

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum SandboxCredentialPrerequisiteError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("renewable Sandbox credential setup is required")
    )]
    SetupRequired,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("required connections have not been verified")
    )]
    ConnectionsRequired { services: Vec<ServiceId> },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Sandbox credential prerequisite unavailable: {0}")
    )]
    Unavailable(String),
}

impl SandboxCredentialPrerequisiteError {
    // Rule — Return the public refusal code for the retained prerequisite error.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_prerequisite_error_rule(self, result)))]
    pub const fn code(&self) -> &'static str {
        let refusal = match self {
            Self::SetupRequired => SandboxCredentialRefusal::SetupRequired,
            Self::ConnectionsRequired { .. } => SandboxCredentialRefusal::ConnectionsRequired,
            Self::Unavailable(_) => SandboxCredentialRefusal::Unavailable,
        };
        refusal.code()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SandboxCredentialRefusal {
    SetupRequired,
    ConnectionsRequired,
    Unavailable,
}

impl SandboxCredentialRefusal {
    /// Rule — Return the exact public code for the Sandbox credential refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_credential_prerequisite_code(self, result)))]
    pub const fn code(self) -> &'static str {
        match self {
            Self::SetupRequired => "sandbox_credential_setup_required",
            Self::ConnectionsRequired => "connections_required",
            Self::Unavailable => "connection_unavailable",
        }
    }
}
