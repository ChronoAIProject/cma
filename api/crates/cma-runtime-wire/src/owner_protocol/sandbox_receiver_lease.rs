#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_receiver_lease_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SANDBOX_RECEIVER_LEASE_MS: u64 = 1_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SANDBOX_STARTUP_RECEIVER_LEASE_MS: u64 = 3_000;
pub const SANDBOX_STARTUP_RECEIVER_HEADER: &str = "x-cma-sandbox-startup-receiver";
pub const SANDBOX_STARTUP_RECEIVER_OPT_IN: &str = "1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SandboxReceiverLease {
    Standard,
    Startup,
}

impl SandboxReceiverLease {
    /// Rule — Return the lifetime fixed by the accepted Sandbox receiver offer.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures sandbox_receiver_lease_ms(self, result),
    ))]
    pub fn millis(self) -> u64 {
        match self {
            Self::Standard => SANDBOX_RECEIVER_LEASE_MS,
            Self::Startup => SANDBOX_STARTUP_RECEIVER_LEASE_MS,
        }
    }
}

/// Rule — Accept the standard offer on any challenge and the startup offer only on an opted-in challenge.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures sandbox_receiver_offer_rule(opted_in, advertised_ms, result),
))]
pub fn sandbox_receiver_offer(opted_in: bool, advertised_ms: u64) -> Option<SandboxReceiverLease> {
    match advertised_ms {
        SANDBOX_RECEIVER_LEASE_MS => Some(SandboxReceiverLease::Standard),
        SANDBOX_STARTUP_RECEIVER_LEASE_MS if opted_in => Some(SandboxReceiverLease::Startup),
        _ => None,
    }
}
