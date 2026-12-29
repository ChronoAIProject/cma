use cma_documents::rules::*;
use vstd::prelude::*;

verus! {

use DocumentError::*;
use DocumentPermission::*;

pub fn check_access() {
    let result = access(false, Some(Read), Some(Comment));
    assert(result == Ok(DocumentAccess::Comment)); // checks access_result with check_access in access_boundary
}

pub fn check_comment() {
    let result = may_comment(DocumentAccess::Read);
    assert(result == Err(NotFound)); // checks comment_result with check_comment in comment_boundary
}

pub fn check_removal() {
    let result = may_remove_comment(false, true);
    assert(result == Ok(())); // checks removal_result with check_removal in removal_boundary
}

pub fn check_recipient() {
    let result = valid_recipient(255, true, false);
    assert(result == true); // checks recipient_result with check_recipient in recipient_boundary
}

pub fn check_publication() {
    let result = publication(true, Some((true, false)));
    assert(result == Err(NotFound)); // checks publication_result with check_publication in publication_boundary
}

pub fn check_source() {
    let result = valid_source(1048576, false);
    assert(result == true); // checks source_result with check_source in source_boundary
}

pub fn check_request() {
    let result = owner_write(1048577, false);
    assert(result == Err(SourceTooLarge)); // checks request_result with check_request in request_boundary
}

pub fn check_title() {
    let result = valid_title(240, true, false);
    assert(result == true); // checks title_result with check_title in title_boundary
}

pub fn check_body() {
    let result = valid_comment(8192, true, false);
    assert(result == true); // checks body_result with check_body in body_boundary
}

pub fn check_operation() {
    let result = operation_key(255, true);
    assert(result == Ok(())); // checks operation_result with check_operation in operation_boundary
}

pub fn check_page() {
    let result = page_limit(50);
    assert(result == Ok(())); // checks page_result with check_page in page_boundary
}

pub fn check_revision() {
    let result = next_revision(1024, false, true, 7, Some(6));
    assert(result == Err(Capacity)); // checks revision_result with check_revision in revision_boundary
}

pub fn check_history() {
    let result = append_revision(256);
    assert(result == Err(Capacity)); // checks history_result with check_history in history_boundary
}

pub fn check_grant() {
    let result = grant(128, true);
    assert(result == Ok(())); // checks grant_result with check_grant in grant_boundary
}

pub fn check_link() {
    let result = add_link(32, true);
    assert(result == Err(Capacity)); // checks link_result with check_link in link_boundary
}

pub fn check_target() {
    let result = comment_target(255, None, 3, true);
    assert(result == Ok(3)); // checks target_result with check_target in target_boundary
}

pub fn check_order() {
    let result = ordered_revision(3, 3, 4);
    assert(result == false); // checks order_result with check_order in order_boundary
}

pub fn check_counts() {
    let result = stored_counts(2, 1, 1, 128, 32, 256, 1024);
    assert(result == true); // checks counts_result with check_counts in counts_boundary
}

pub fn check_metadata() {
    let result = metadata_fits(128, 31, 12587008);
    assert(result == true); // checks metadata_result with check_metadata in metadata_boundary
}

pub fn check_write() {
    let result = write_fits(true, false, 1025, 0);
    assert(result == false); // checks write_result with check_write in write_boundary
}

pub fn check_replay() {
    let result = replay(false, false);
    assert(result == Err(NotFound)); // checks replay_result with check_replay in replay_boundary
}

pub fn check_deletion() {
    let result = deletion_revision(4, 3);
    assert(result == Err(Conflict)); // checks deletion_result with check_deletion in deletion_boundary
}

pub fn check_generation() {
    let result = valid_generation(9007199254740991);
    assert(result == true); // checks generation_result with check_generation in generation_boundary
}

pub fn check_advance() {
    let result = advance(9007199254740991);
    assert(result == Err(Capacity)); // checks advance_result with check_advance in advance_boundary
}

pub fn check_quota() {
    let result = quota([100, 0, 32768], [1, 1, 1], [100, 1073741824, 32768]);
    assert(result == Err(QuotaExceeded(DocumentQuotaRefusal { document_count: true, retained_bytes: false, retained_objects: true }))); // checks quota_result with check_quota in quota_boundary
}

}
