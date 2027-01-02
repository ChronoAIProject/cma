//! Decide which committed Account drain evidence may be published.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completion_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionProof {
    Legacy,
    Exact,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(kind =>
    ensures account_completion_proof_kind_rule(present, stored, expected, kind),
))]
pub fn completion_proof_kind(
    present: bool,
    stored: Option<&str>,
    expected: &str,
) -> CompletionProof {
    if !present {
        CompletionProof::Legacy
    } else if stored == Some(expected) {
        CompletionProof::Exact
    } else {
        CompletionProof::Invalid
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionReceipt {
    Exact,
    Missing,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionPublication {
    Hold,
    SaveProof,
    Emit,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures account_completion_publication_rule(kind, receipt, plan),
))]
pub fn completion_publication(
    kind: CompletionProof,
    receipt: CompletionReceipt,
) -> CompletionPublication {
    match (kind, receipt) {
        (CompletionProof::Exact, CompletionReceipt::Exact | CompletionReceipt::Missing) => {
            CompletionPublication::Emit
        }
        (CompletionProof::Legacy, CompletionReceipt::Exact) => CompletionPublication::SaveProof,
        _ => CompletionPublication::Hold,
    }
}
