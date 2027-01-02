//! When a retiring reservation may give up its Home.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::prepared_state::WarmSandboxState;

#[cfg(verus_keep_ghost)]
include!("prepared_retirement_spec.rs");

/// Whether the worker may clean up after a reservation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementGate {
    /// The cleanup has ended already.
    Ended,
    /// The stored state does not allow a cleanup.
    NotRetiring,
    Start,
}

/// The stored cleanup of the Home that a reservation names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetiringHome {
    /// The Home names the claim that owns it.
    pub owned: bool,
    /// The objects that the cleanup removes are stored.
    pub planned: bool,
    /// The provider has confirmed their absence.
    pub cleaned: bool,
}

/// What a retiring reservation does about its Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeCleanup {
    /// There is no Home.
    Nothing,
    /// The owner of the Home is unknown, so nothing may be removed.
    OwnerUnknown,
    /// Clean up, and read again while the provider still removes the stored objects.
    CleanUp { reads_again: bool },
}

/// Rule — Only the stored Retiring state starts a cleanup, and a retired reservation stays as it is.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retirement_gate_rule(state, r)))]
pub fn retirement_gate(state: WarmSandboxState) -> RetirementGate {
    match state {
        WarmSandboxState::Retired => RetirementGate::Ended,
        WarmSandboxState::Retiring => RetirementGate::Start,
        WarmSandboxState::Preparing
        | WarmSandboxState::Bootstrapping
        | WarmSandboxState::Ready
        | WarmSandboxState::Claimed => RetirementGate::NotRetiring,
    }
}

/// Rule — A Home without its owning claim is never removed. The read repeats only for a stored cleanup that is not confirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures home_cleanup_rule(home, r)))]
pub fn home_cleanup(home: Option<RetiringHome>) -> HomeCleanup {
    match home {
        None => HomeCleanup::Nothing,
        Some(home) => {
            if !home.owned {
                return HomeCleanup::OwnerUnknown;
            }
            HomeCleanup::CleanUp {
                reads_again: home.planned && !home.cleaned,
            }
        }
    }
}

/// Rule — A failed cleanup read repeats only while the provider is unavailable and time is left.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cleanup_read_rule(unavailable, expired, r)))]
pub fn cleanup_read_repeats(unavailable: bool, expired: bool) -> bool {
    unavailable && !expired
}
