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

pub fn check_hex() {
    let result = lower_hex(&[97, 48, 102], 3);
    assert(result == true); // checks hex_result with check_hex in hex_boundary
}

pub fn check_subject() {
    let result = valid_subject(255, false);
    assert(result == true); // checks subject_result with check_subject in subject_boundary
}

pub fn check_principal() {
    let result = principal(true, false);
    assert(result == Err(NotFound)); // checks principal_result with check_principal in principal_boundary
}

pub fn check_update() {
    let result = valid_update(None, None);
    assert(result == false); // checks update_result with check_update in update_boundary
}

pub fn check_origin() {
    let result = valid_origin(Some((true, false)));
    assert(result == false); // checks origin_result with check_origin in origin_boundary
}

pub fn check_integrity() {
    let result = source_integrity(3, 3, false);
    assert(result == Err(Corrupt)); // checks integrity_result with check_integrity in integrity_boundary
}

pub fn check_last() {
    let result = last_revision(5, 4, true, true, true);
    assert(result == false); // checks last_result with check_last in last_boundary
}

pub fn check_tombstone() {
    let result = tombstone_replay(true, false, false);
    assert(result == Err(NotFound)); // checks tombstone_result with check_tombstone in tombstone_boundary
}

pub fn check_replacement() {
    let result = replacement(4, 6);
    assert(result == Err(Corrupt)); // checks replacement_result with check_replacement in replacement_boundary
}

pub fn check_frame() {
    let result = receipt_frame(true, 1);
    assert(result == false); // checks frame_result with check_frame in frame_boundary
}

pub fn check_deletion_receipt() {
    let result = deletion_receipt(false, true, true, true, 1);
    assert(result == Err(Corrupt)); // checks deletion_receipt_result with check_deletion_receipt in deletion_receipt_boundary
}

pub fn check_delete_generation() {
    let result = delete_generation(2);
    assert(result == true); // checks delete_generation_result with check_delete_generation in delete_generation_boundary
}

pub fn check_chunk() {
    let result = chunk_fits(5, 3, 8);
    assert(result == true); // checks chunk_result with check_chunk in chunk_boundary
}

pub fn check_page_size() {
    let result = page_size(None);
    assert(result == 25); // checks page_size_result with check_page_size in page_size_boundary
}

pub fn check_recipient_admission() {
    let result = recipient_admission(false, true, false);
    assert(result == Err(InvalidShareRecipient)); // checks recipient_admission_result with check_recipient_admission in recipient_admission_boundary
}

pub fn check_publication_source() {
    let result = publication_source(true, true, 1, 1, None);
    assert(result == Ok(())); // checks publication_source_result with check_publication_source in publication_source_boundary
}

pub fn check_write_generation() {
    let result = write_generation(None);
    assert(result == 1); // checks write_generation_result with check_write_generation in write_generation_boundary
}

pub fn check_reservation() {
    let result = reservation(true, true, true, 1);
    assert(result == Ok(())); // checks reservation_result with check_reservation in reservation_boundary
}

pub fn check_tombstone_revision() {
    let result = tombstone_revision(0, 1);
    assert(result == false); // checks tombstone_revision_result with check_tombstone_revision in tombstone_revision_boundary
}

pub fn check_deletion_available() {
    let result = deletion_available(true, false);
    assert(result == false); // checks deletion_available_result with check_deletion_available in deletion_available_boundary
}

pub fn check_activation() {
    let result = activation(true, true, true, Some(true));
    assert(result == Ok(true)); // checks activation_result with check_activation in activation_boundary
}

pub fn check_fingerprint() {
    let result = mutation_replay(false);
    assert(result == Err(IdempotencyConflict)); // checks fingerprint_result with check_fingerprint in fingerprint_boundary
}

pub fn check_revocation() {
    let result = revocation(false);
    assert(result == Err(NotFound)); // checks revocation_result with check_revocation in revocation_boundary
}

pub fn check_renewal() {
    let result = renewal(SourceState::Published, Some((true, false)));
    assert(result == Err(Conflict)); // checks renewal_result with check_renewal in renewal_boundary
}

pub fn check_claim() {
    let result = delete_claim(SourceState::DeletePending, true, true, 2, Some(4));
    assert(result == Ok(4)); // checks claim_result with check_claim in claim_boundary
}

pub fn check_settlement() {
    let result = settlement(SourceState::DeletePending, true, false);
    assert(result == Err(Conflict)); // checks settlement_result with check_settlement in settlement_boundary
}

pub fn check_recreation() {
    let result = recreation(SourceState::Settled, Some(4));
    assert(result == Ok(5)); // checks recreation_result with check_recreation in recreation_boundary
}

pub fn check_charge() {
    let result = charge_plan([0, 0, 0], [1, 2, 1], true, 2, true);
    assert(result is Ok && result->Ok_0@ == seq![ChargeEffect::InsertDocument, ChargeEffect::OpenSlot, ChargeEffect::InsertObject, ChargeEffect::ChargeOwner { documents: 1, bytes: 2, objects: 1 }, ChargeEffect::ReserveAuthority { generations: true }]); // checks charge_result with check_charge in charge_boundary
}

pub fn check_commit_target() {
    let result = commit_target(true, true);
    assert(result == CommitTarget::Recipient); // checks commit_target_result with check_commit_target in commit_target_boundary
}

}
