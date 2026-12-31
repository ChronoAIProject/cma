#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SizingStart<Proof> {
    Conflict,
    ReadProof(Proof),
    Uncertified,
}

/// A stale turn needs a nonempty active segment before sizing the certificate.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures capture_sizing_start_rule(active_count, proof, result),
))]
pub fn sizing_start<Proof>(active_count: i64, proof: Option<Proof>) -> SizingStart<Proof> {
    if active_count == 0 {
        return SizingStart::Conflict;
    }
    match proof {
        Some(proof) => SizingStart::ReadProof(proof),
        None => SizingStart::Uncertified,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SizingRead {
    OverBudget(i64),
    Latest,
    Aggregate,
}

/// Size the latest row after a fitting certificate, otherwise size the retained tail.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures capture_sizing_read_rule(proof_bytes, active_bytes, remaining, result),
))]
pub fn sizing_read(proof_bytes: Option<i64>, active_bytes: i64, remaining: i64) -> SizingRead {
    match proof_bytes {
        Some(bytes) if bytes > remaining => SizingRead::OverBudget(bytes),
        Some(_) => SizingRead::Latest,
        None if active_bytes > remaining => SizingRead::OverBudget(active_bytes),
        None => SizingRead::Aggregate,
    }
}
