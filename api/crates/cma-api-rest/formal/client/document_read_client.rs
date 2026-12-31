use cma_api_rest::document_read_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_document_refusal(reason: DocumentRefusal) {
    let actual = document_refusal(reason);
    assert(reason is NotFound ==> actual.0 == 404 && actual.1 == "document_not_found"); // checks document_refusal_rule with document_read_client::check_document_refusal in document_read_and_quota_rules_preserve_public_refusals
    let deleted = document_refusal(DocumentRefusal::AccountDeletionInProgress);
    let unavailable = document_refusal(DocumentRefusal::RecipientDirectoryUnavailable);
    let conflict = document_refusal(DocumentRefusal::Conflict);
    assert(deleted == (403,"account_deletion_in_progress") && unavailable == (503,"recipient_directory_unavailable") && conflict == (409,"document_revision_conflict"));
}

pub fn check_document_limits(reason: DocumentRefusal) {
    let result = document_limit_reasons(reason);
    assert(reason is Capacity ==> result@[0] == Some(DocumentLimit::Other)); // checks document_limit_reasons_rule with document_read_client::check_document_limits in document_read_and_quota_rules_preserve_public_refusals
    let exceeded = document_limit_reasons(DocumentRefusal::QuotaExceeded { document_count:true, retained_bytes:false, retained_objects:true });
    let absent = document_limit_reasons(DocumentRefusal::NotFound);
    assert(exceeded@[0] == Some(DocumentLimit::DocumentCount) && exceeded@[1].is_none() && exceeded@[2] == Some(DocumentLimit::RetainedObjects));
    assert(absent@[0].is_none() && absent@[1].is_none() && absent@[2].is_none());
}

pub fn check_quota_projection(snapshot: QuotaObservation, deletion_available: bool) {
    let projected = quota_projection(snapshot, deletion_available);
    assert(projected.deletion_available == deletion_available); // checks quota_projection_rule with document_read_client::check_quota_projection in document_read_and_quota_rules_preserve_public_refusals
    assert(projected.measures.is_some() <==> snapshot is Ready);
    let disabled = quota_projection(QuotaObservation::Disabled, false);
    let ready = quota_projection(QuotaObservation::Ready { usage:[1,2,3],limits:[4,5,6], reclaim: Some(ReclaimState::Pending) },true);
    assert(disabled.measures.is_none() && disabled.reclaim.is_none() && disabled.state == QuotaState::Disabled);
    assert(ready.measures.is_some() && ready.measures.unwrap()@[0] == (1u64,4u64) && ready.measures.unwrap()@[1] == (2u64,5u64) && ready.measures.unwrap()@[2] == (3u64,6u64) && ready.reclaim == Some(ReclaimState::Pending));
}

pub fn check_document_observation(observed: Result<u16,u8>) {
    let result = document_observation(observed);
    assert(result.is_some() == (observed is Ok)); // checks document_observation_rule with document_read_client::check_document_observation in document_read_and_quota_rules_preserve_public_refusals
    assert(result.is_some() ==> result.unwrap() == observed->Ok_0);
    let accepted = document_observation(Ok::<u16,u8>(51));
    let refused = document_observation(Err::<u16,u8>(52));
    assert(accepted == Some(51) && refused.is_none());
}

pub fn check_document_read_inputs(query: Result<u16,u8>, token: Result<u32,u8>) {
    let result = document_read_inputs(query, token);
    assert(query is Err ==> result == Err(DocumentReadInputError::Query(query->Err_0))); // checks document_read_inputs_rule with document_read_client::check_document_read_inputs in document_read_and_quota_rules_preserve_public_refusals
    assert(query is Ok && token is Err ==> result == Err(DocumentReadInputError::Token(token->Err_0)));
    let accepted = document_read_inputs(Ok::<u16,u8>(9), Ok::<u32,u8>(15));
    let refused = document_read_inputs(Err::<u16,u8>(3), Err::<u32,u8>(4));
    assert(accepted == Ok((9,15)) && refused == Err(DocumentReadInputError::Query(3)));
}

pub fn check_document_cursor(cursor: Option<Result<u64,u8>>) {
    let result = document_revision_cursor(cursor);
    assert(cursor.is_none() ==> result == Some(0)); // checks document_revision_cursor_rule with document_read_client::check_document_cursor in document_read_and_quota_rules_preserve_public_refusals
    let accepted = document_revision_cursor(Some(Ok::<u64,u8>(u64::MAX)));
    let refused = document_revision_cursor(Some(Err::<u64,u8>(2)));
    assert(accepted == Some(u64::MAX) && refused.is_none());
}

}
