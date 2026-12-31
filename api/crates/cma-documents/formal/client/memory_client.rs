use cma_documents::document_artifacts::BlobDeletion;
use cma_documents::rules::memory::*;
use cma_documents::rules::{after_cursor_result, is_prefix, DocumentError, DocumentShare};
use vstd::prelude::*;

verus! {

pub fn check_tombstone_owner(stored: &str) {
    let same = memory_tombstone_owner(stored, stored);
    let foreign = memory_tombstone_owner("owner", "guest");
    proof {
        reveal_strlit("owner");
        reveal_strlit("guest");
    }
    assert(same == Ok(()) && foreign == Err(DocumentError::Corrupt)); // checks memory_tombstone_owner_result with memory_client::check_tombstone_owner in memory_document_store_preserves_owner_revision_and_tombstones
}

pub fn check_document_version(owner: &str, revision: u64) {
    let exact = memory_document_version(Some((owner, revision)), owner, revision);
    let missing = memory_document_version(None, owner, revision);
    let other_owner = memory_document_version(Some(("guest", 3)), "owner", 3);
    let other_version = memory_document_version(Some((owner, 4)), owner, 3);
    proof {
        reveal_strlit("owner");
        reveal_strlit("guest");
    }
    assert(exact && !missing && !other_owner && !other_version); // checks memory_document_version_result with memory_client::check_document_version in memory_document_store_preserves_owner_revision_and_tombstones
}

pub fn check_recipient_registered(subject: &str, registered: String) {
    let absent = memory_recipient_registered(&[], subject);
    let one = [registered];
    let exact = memory_recipient_registered(&one, one[0].as_str());
    assert(!absent && exact); // checks memory_recipient_registered_result with memory_client::check_recipient_registered in memory_directory_preserves_exact_identity_and_literal_order
}

pub fn check_literal_contains() {
    let text = [4u8, 5, 6];
    let query = [5u8, 6];
    let empty_query: [u8; 0] = [];
    let middle = memory_literal_contains(&text, &query);
    let empty = memory_literal_contains(&text, &empty_query);
    let too_long = memory_literal_contains(&query, &text);
    proof {
        assert(text@.skip(1) =~= query@);
        assert(is_prefix(text@.skip(1), query@));
        assert(0 <= 1int < text@.len() - query@.len() + 1);
        assert(recipient_match_before(text@, query@, text@.len() - query@.len() + 1));
    }
    assert(middle); // checks memory_literal_contains_result with memory_client::check_literal_contains in memory_directory_preserves_exact_identity_and_literal_order
    proof {
        let nil = empty_query@;
        assert(is_prefix(text@.skip(0), nil));
        assert(recipient_match_before(text@, nil, text@.len() as int + 1));
        assert(!recipient_match_before(query@, text@, query@.len() - text@.len() + 1));
    }
    assert(empty && !too_long);
}

pub fn check_blob_removal() {
    let absent = memory_blob_removal::<u8>(None);
    let removed = memory_blob_removal(Some(3u8));
    assert(absent is Absent && removed is Deleted); // checks memory_blob_removal_result with memory_client::check_blob_removal in memory_blob_maintenance_deletes_idempotently_and_allows_rewrite
}

pub fn check_new_document() {
    let empty = memory_new_document(false, false);
    let live = memory_new_document(true, false);
    let deleted = memory_new_document(false, true);
    assert(empty && !live && !deleted); // checks memory_new_document_result with memory_client::check_new_document in memory_document_store_preserves_owner_revision_and_tombstones
}

pub fn check_blob_write() {
    let content = [9u8, 8];
    let mismatch = [9u8, 7];
    let prefix = [9u8];
    let absent = memory_blob_write(None, &content);
    let same = memory_blob_write(Some(&content), &content);
    let other = memory_blob_write(Some(&content), &mismatch);
    let shorter = memory_blob_write(Some(&content), &prefix);
    proof {
        assert(content@[1] != mismatch@[1]);
        assert(content@.len() != prefix@.len());
    }
    assert(shorter == Err(DocumentError::Corrupt)); // checks memory_blob_write_result with memory_client::check_blob_write in memory_blob_rewrite_requires_the_exact_original_bytes
    assert(absent == Ok(()) && same == Ok(()) && other == Err(DocumentError::Corrupt));
}

pub fn check_blob_read() {
    let actual = memory_blob_read(Some(7u8));
    let absent = memory_blob_read::<u8>(None);
    assert(actual == Ok(7u8) && absent == Err(DocumentError::Unavailable)); // checks memory_blob_read_result with memory_client::check_blob_read in memory_blob_rewrite_requires_the_exact_original_bytes
}

pub fn check_listing_scope(owner: &str, shares: &[DocumentShare]) {
    let owned = memory_listing_scope(owner, shares, owner, Some("owned"));
    let shared = memory_listing_scope(owner, shares, owner, Some("shared"));
    let outsider = memory_listing_scope("owner", &[], "reader", None);
    proof {
        reveal_strlit("owner");
        reveal_strlit("reader");
        reveal_strlit("owned");
        reveal_strlit("shared");
    }
    assert(owned && !shared && !outsider); // checks memory_listing_scope_result with memory_client::check_listing_scope in memory_document_store_preserves_scope_search_and_cursor
}

pub fn check_listing_position() {
    let current = [5u8];
    let older = [4u8];
    let title = [0u8, 6, 7];
    let unrelated = [2u8];
    let empty_query: [u8; 0] = [];
    let same = memory_listing_position(&current, &title, Some(&current), None);
    let visible = memory_listing_position(&current, &title, Some(&older), None);
    let title_longer_than_search = memory_listing_position(&current, &title, None, Some(&empty_query));
    let search_longer_than_title = memory_listing_position(&current, &unrelated, None, Some(&title));
    proof {
        assert(after_cursor_result(current@, current@, false));
        assert(after_cursor_result(current@, older@, true));
    }
    assert(!same && visible); // checks memory_listing_position_result with memory_client::check_listing_position in memory_document_store_preserves_scope_search_and_cursor
    proof {
        let nil = empty_query@;
        assert(is_prefix(title@.skip(0), nil));
        assert(recipient_match_before(title@, nil, title@.len() as int + 1));
        assert(!recipient_match_before(unrelated@, title@, unrelated@.len() - title@.len() + 1));
    }
    assert(title_longer_than_search && !search_longer_than_title);
}

pub fn check_blob_position() {
    let current = [1u8, 5];
    let prefix = [1u8];
    let older = [1u8, 4];
    let unrelated = [2u8];
    let equal = memory_blob_position(&current, &prefix, Some(&current));
    let subsequent = memory_blob_position(&current, &prefix, Some(&older));
    let foreign = memory_blob_position(&current, &unrelated, None);
    proof {
        assert(is_prefix(current@, prefix@));
        assert(!is_prefix(current@, unrelated@));
        assert(after_cursor_result(current@, current@, false));
        assert(after_cursor_result(current@, older@, true));
    }
    assert(!equal && subsequent && !foreign); // checks memory_blob_position_result with memory_client::check_blob_position in memory_blob_maintenance_pages_stably_and_refuses_foreign_prefixes
}

}
