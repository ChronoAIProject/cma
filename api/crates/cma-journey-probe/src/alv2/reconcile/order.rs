//! Physical-before-terminal rollback ordering from independent witnesses.
use super::combine;
use crate::alv2::{
    evidence::{causal_order, sample_latency, CausalScope, Elapsed, VerifiedCausalProof},
    types::{Clock, Event, Source, Verdict},
};

/// Require separately witnessed commit, physical quiescence and terminal commit.
pub fn rollback_order(
    fencing: &Event,
    physical: &Event,
    terminal: &Event,
    clocks: &[Clock],
) -> Verdict {
    if fencing.witness.source != Source::MongoMajority
        || terminal.witness.source != Source::MongoMajority
        || !matches!(
            physical.witness.source,
            Source::Runtime | Source::K8sOperator
        )
    {
        return Verdict::Fail;
    }
    combine([(fencing, physical), (physical, terminal)].map(|(a, b)| {
        sample_latency(&a.at, &b.at, clocks).map_or(Verdict::Blocked, Elapsed::strictly_ordered)
    }))
}

/// The same rollback order with independently verified proof-to-commit links
/// for events whose conservative clock intervals overlap.
pub fn rollback_order_with_proofs(
    fencing: &Event,
    physical: &Event,
    terminal: &Event,
    clocks: &[Clock],
    scope: &CausalScope,
    proofs: [Option<&VerifiedCausalProof>; 2],
) -> Verdict {
    if fencing.witness.source != Source::MongoMajority
        || terminal.witness.source != Source::MongoMajority
        || !matches!(
            physical.witness.source,
            Source::Runtime | Source::K8sOperator
        )
    {
        return Verdict::Fail;
    }
    combine([
        causal_order(fencing, physical, clocks, scope, proofs[0]),
        causal_order(physical, terminal, clocks, scope, proofs[1]),
    ])
}
