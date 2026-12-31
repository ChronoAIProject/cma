//! Owner and state requirements for a retained Launch Home reservation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("launch_home_transfer_rules_spec.rs");

// Verus uses the prelude macro. Rust erases the proof hints.
mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchHomeReservation<T> {
    Legacy,
    Reserved(T),
    Reused(T),
}

impl<T> LaunchHomeReservation<T> {
    // Rule — Only a reused receipt checks operator capacity policy.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_home_operator_result(self, result)))]
    pub fn checks_operator(&self) -> bool {
        matches!(self, Self::Reused(_))
    }

    // Rule — Count pending work when the reservation has a retained receipt.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_home_pending_result(self, result)))]
    pub fn counts_pending(&self) -> bool {
        !matches!(self, Self::Legacy)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchHomeTransfer<'a, T> {
    pub launch: &'a T,
    pub state: &'static str,
    pub decrement: bool,
}

// Rule — Only this owner's reserved or reused receipt can bind the original Launch. All other states refuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures classify_launch_home_result(launch, owner, recorded, state, result)))]
pub fn classify_launch_home<T>(
    launch: T,
    owner: &str,
    recorded: Option<&str>,
    state: Option<&str>,
) -> Option<LaunchHomeReservation<T>> {
    if recorded != Some(owner) {
        return None;
    }
    proof! {
        assert("reserved"@ != "reused"@) by(compute);
    }
    if state == Some("reserved") {
        Some(LaunchHomeReservation::Reserved(launch))
    } else if state == Some("reused") {
        Some(LaunchHomeReservation::Reused(launch))
    } else {
        None
    }
}

// Rule — A retained receipt consumes the exact Launch in its original state. Only a reserved receipt decrements the pending counter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_home_transfer_result(reservation, result)))]
pub fn launch_home_transfer<T>(
    reservation: &LaunchHomeReservation<T>,
) -> Option<LaunchHomeTransfer<'_, T>> {
    match reservation {
        LaunchHomeReservation::Legacy => None,
        LaunchHomeReservation::Reserved(launch) => Some(LaunchHomeTransfer {
            launch,
            state: "reserved",
            decrement: true,
        }),
        LaunchHomeReservation::Reused(launch) => Some(LaunchHomeTransfer {
            launch,
            state: "reused",
            decrement: false,
        }),
    }
}

// Rule — A capacity write must match exactly one row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_home_write_result(matched, refusal, result)))]
pub fn require_launch_home_write<E>(matched: u64, refusal: E) -> Result<(), E> {
    if matched == 1 {
        Ok(())
    } else {
        Err(refusal)
    }
}

// Rule — Keep the decoded pending count. Any unusable count receives the existing capacity refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_launch_home_count_result(decoded, refusal, result)))]
pub fn pending_launch_home_count<E, F>(decoded: Result<u64, E>, refusal: F) -> Result<u64, F> {
    match decoded {
        Ok(count) => Ok(count),
        Err(_) => Err(refusal),
    }
}
