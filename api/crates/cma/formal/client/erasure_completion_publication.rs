use cma::store::account_erasure::completion_rules::*;
use vstd::prelude::*;

verus! {

fn a_malformed_present_completion_proof_cannot_be_legacy() {
    let legacy = completion_proof_kind(false, None, "proof");
    let exact = completion_proof_kind(true, Some("proof"), "proof");
    let malformed = completion_proof_kind(true, None, "proof");
    let wrong = completion_proof_kind(true, Some("wrong"), "proof");
    assert(legacy is Legacy && exact is Exact && malformed is Invalid && wrong is Invalid); // checks account_completion_proof_kind_rule with a_malformed_present_completion_proof_cannot_be_legacy in store::account_erasure::executor::evidence::tests::publication_requires_exact_receipt_or_retained_proof
}

fn a_current_invalid_receipt_cannot_use_the_retained_proof() {
    let expired = completion_publication(CompletionProof::Exact, CompletionReceipt::Missing);
    let damaged = completion_publication(CompletionProof::Exact, CompletionReceipt::Invalid);
    let no_evidence = completion_publication(CompletionProof::Invalid, CompletionReceipt::Exact);
    let upgrade = completion_publication(CompletionProof::Legacy, CompletionReceipt::Exact);
    let no_receipt = completion_publication(CompletionProof::Legacy, CompletionReceipt::Missing);
    assert(expired is Emit && damaged is Hold && no_evidence is Hold && upgrade is SaveProof && no_receipt is Hold); // checks account_completion_publication_rule with a_current_invalid_receipt_cannot_use_the_retained_proof in store::account_erasure::executor::evidence::tests::publication_requires_exact_receipt_or_retained_proof
}

}
