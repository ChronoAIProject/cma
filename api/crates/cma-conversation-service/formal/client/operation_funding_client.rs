use cma_conversation_service::operation_funding::rules::{
    funded_parent, funding_outcome, FundingEvidence, FundingOutcome,
};
use vstd::prelude::*;

verus! {

pub fn check_funded_parent(owner: &str, observed: &str) {
    proof { reveal_strlit("original"); reveal_strlit("other"); }
    let exact = funded_parent("original", "original");
    assert(exact); // checks funded_parent_rule with operation_funding_client::check_funded_parent in operation_funding::funding_preserves_owner_and_write_evidence
    let foreign = funded_parent("original", "other");
    assert(!foreign);
    let result = funded_parent(owner, observed);
    assert(result == (owner@ == observed@));
}

pub fn check_funding_outcome(evidence: FundingEvidence<u8>, original: &str) {
    let first = funding_outcome(FundingEvidence::ReadbackFailed(7u8), None);
    assert(first == FundingOutcome::Reconcile(7u8)); // checks funding_outcome_rule with operation_funding_client::check_funding_outcome in operation_funding::funding_preserves_owner_and_write_evidence
    let unresolved = funding_outcome(FundingEvidence::ReadbackFailed(7u8), Some(original));
    assert(unresolved is Ambiguous);
    let result = funding_outcome(evidence, Some(original));
    assert(result is Confirm <==> evidence is Finished);
    if let FundingOutcome::RefuseBeforeWrite(detail) = result { assert(detail@ == original@); }
}

}
