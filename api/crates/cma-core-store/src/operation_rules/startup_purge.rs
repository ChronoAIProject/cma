//! Decide which retained evidence can confirm a failed startup.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_purge_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupProof {
    MissingSlot,
    Purge { stored: Option<i64>, observed: u64 },
    Checkout { observed_on_purge: bool, effect_refused: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupProofRefusal {
    MissingSlot,
    Fence,
    CheckoutCause,
}

// Rule — A Purge requires the same representable reservation fence. Only a checkout observed on Purge may bypass EffectRefused.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures startup_proof_rule(input, answer)))]
pub fn startup_proof(input: StartupProof) -> Result<(), StartupProofRefusal> {
    match input {
        StartupProof::MissingSlot => Err(StartupProofRefusal::MissingSlot),
        StartupProof::Purge { stored, observed } => {
            if observed <= i64::MAX as u64 && stored == Some(observed as i64) {
                Ok(())
            } else {
                Err(StartupProofRefusal::Fence)
            }
        }
        StartupProof::Checkout { observed_on_purge, effect_refused } => {
            if observed_on_purge || effect_refused {
                Ok(())
            } else {
                Err(StartupProofRefusal::CheckoutCause)
            }
        }
    }
}
