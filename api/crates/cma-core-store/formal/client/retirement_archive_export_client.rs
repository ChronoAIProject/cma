use cma_core_store::retirement_archive::export_rules::*;
use vstd::prelude::*;

verus! {

fn check_archive_historical_request() {
    let own = archive_historical_request(true, true, true);
    let operation = archive_historical_request(false, true, true);
    let request = archive_historical_request(true, false, true);
    let source = archive_historical_request(true, true, false);
    assert(own && !operation && !request && !source); // checks archive_historical_request_rule with check_archive_historical_request in retirement_archive_export::an_archive_belongs_to_one_request
}

fn check_archive_parent() {
    let source = archive_parent_check(false, false);
    let pending = archive_parent_check(true, true);
    let settled = archive_parent_check(true, false);
    assert(source == ArchiveParentCheck::Source && pending == ArchiveParentCheck::Accepted && settled == ArchiveParentCheck::Refuse); // checks archive_parent_rule with check_archive_parent in retirement_archive_export::the_sandbox_row_is_pending_or_still_the_source
}

fn check_archive_absent_collection() {
    let absent = archive_collection_absent(true, false);
    let present = archive_collection_absent(true, true);
    let required = archive_collection_absent(false, false);
    assert(absent && !present && !required); // checks archive_absent_collection_rule with check_archive_absent_collection in retirement_archive_export::only_a_missing_optional_collection_is_empty
}

fn check_archive_total() {
    let full = archive_total_allowed(2_000_000, 34_359_738_368);
    let rows = archive_total_allowed(2_000_001, 0);
    let bytes = archive_total_allowed(0, 34_359_738_369);
    assert(full && !rows && !bytes); // checks archive_total_rule with check_archive_total in retirement_archive_export::an_archive_has_a_limit_of_rows_and_bytes
}

fn check_archive_chunk() {
    let empty = archive_chunk_full(0, 4_194_305);
    let exact = archive_chunk_full(1, 4_194_303);
    let over = archive_chunk_full(1, 4_194_304);
    assert(!empty && !exact && over); // checks archive_chunk_rule with check_archive_chunk in retirement_archive_export::a_started_object_is_closed_before_it_is_too_large
}

fn check_archive_object() {
    let same = archive_object_matches(3, 3, true);
    let length = archive_object_matches(3, 4, true);
    let content = archive_object_matches(3, 3, false);
    assert(same && !length && !content); // checks archive_object_rule with check_archive_object in retirement_archive_export::a_stored_object_has_the_same_length_and_content
}

fn check_archive_digest(stored: &str, other: &str)
    requires stored@ != other@,
{
    let same = archive_digest_matches(stored, stored);
    let different = archive_digest_matches(stored, other);
    assert(same && !different); // checks archive_digest_rule with check_archive_digest in retirement_archive_export::a_digest_is_compared_as_text
}

fn check_archive_document() {
    let deleted = archive_document_objects(true, None);
    let live = archive_document_objects(false, Some(1));
    let newer = archive_document_objects(false, Some(2));
    let missing = archive_document_objects(false, None);
    assert(deleted == DocumentObjects::None && live == DocumentObjects::Read && newer == DocumentObjects::Refuse && missing == DocumentObjects::Refuse); // checks archive_document_rule with check_archive_document in retirement_archive_export::a_deleted_document_adds_nothing_and_an_unknown_one_refuses
}

}
