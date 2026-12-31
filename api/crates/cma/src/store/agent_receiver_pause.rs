//! Lend the core store's receiver proofs the decoders of this store.
#[path = "agent_receiver_pause/retirement.rs"]
mod retirement;

#[cfg(test)]
#[path = "agent_receiver_replacement_tests.rs"]
mod replacement_tests;

pub(crate) use cma_core_store::agent_receiver_pause::pause_receipt_sha256;
pub(super) use cma_core_store::agent_receiver_pause::{
    committed_replacement, committed_revive_failure, retain_revive_predecessor, RetirementPause,
    RetirementReplacement, RevivePauseProof,
};
