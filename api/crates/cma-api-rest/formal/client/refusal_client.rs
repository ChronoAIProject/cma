use cma_api_rest::refusal_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_deletion_refusal(reason: DeletionRefusal) {
    let result = deletion_refusal(reason);
    assert(reason is InvalidIdempotencyKey ==> result.is_none()); // checks deletion_refusal_rule with refusal_client::check_deletion_refusal in account_deletion_refusals_preserve_public_problem_documents
    assert(reason is RecoveryRequired ==> result.is_some() && result.unwrap().0 == 409);
    let invalid_key = deletion_refusal(DeletionRefusal::InvalidIdempotencyKey);
    let blocked = deletion_refusal(DeletionRefusal::InProgress);
    assert(invalid_key.is_none());
    assert(blocked.is_some() && blocked.unwrap().0 == 403 && blocked.unwrap().3@ == "account_deletion_in_progress"@);
}

pub fn check_funding_refusal(reason: FundingRefusal) {
    let result = funding_refusal(reason);
    assert(reason is Insufficient ==> result.0 == 402); // checks funding_refusal_rule with refusal_client::check_funding_refusal in model_funding_refusals_keep_the_original_request_guidance
    assert(reason is Forbidden ==> result.0 == 403 && result.3@ == "forbidden"@);
    let insufficient = funding_refusal(FundingRefusal::Insufficient);
    let unconfirmed = funding_refusal(FundingRefusal::NoReservation);
    assert(insufficient.0 == 402 && insufficient.3@ == "model_funding_insufficient"@);
    assert(unconfirmed.0 == 503 && unconfirmed.1@ == "model-funding-reconciliation-required"@);
}

pub fn check_revocation_refusal(reason: RevocationRefusal) {
    let result = revocation_refusal(reason);
    assert(reason is AuthorityChanged ==> result.0 == 404); // checks revocation_refusal_rule with refusal_client::check_revocation_refusal in revocation_refusals_preserve_retry_guards
    assert(reason is Closing ==> result.0 == 409 && result.3@ == "resource_revocation_conflict"@);
    let capacity = revocation_refusal(RevocationRefusal::Capacity);
    let unavailable = revocation_refusal(RevocationRefusal::Disabled);
    assert(capacity.0 == 429 && capacity.3@ == "resource_revocation_capacity"@);
    assert(unavailable.0 == 503 && unavailable.3@ == "resource_revocation_unavailable"@);
}

}
