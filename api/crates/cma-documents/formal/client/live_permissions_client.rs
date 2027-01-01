use cma_documents::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_grant_subject(caller: &str) {
    let same = grant_subject(caller, caller);
    assert(same == Err(DocumentError::InvalidShareRecipient)); // checks grant_subject_result with live_permissions_client::check_grant_subject in live_permission_boundaries
}

pub fn check_grant_recipient_standing(erasing: bool) {
    let outcome = grant_recipient_standing(erasing);
    assert(outcome == if erasing { Err(DocumentError::ShareRecipientUnavailable) } else { Ok(()) }); // checks grant_recipient_standing_result with live_permissions_client::check_grant_recipient_standing in live_permission_boundaries
}

pub fn check_live_document_row(tombstone: Result<Option<u64>, DocumentError>) {
    let live = live_document_row(tombstone);
    assert(live == match tombstone { Ok(None) => Ok(true), Ok(Some(_)) => Ok(false), Err(error) => Err(error) }); // checks live_document_row_result with live_permissions_client::check_live_document_row in live_permission_boundaries
}

}
