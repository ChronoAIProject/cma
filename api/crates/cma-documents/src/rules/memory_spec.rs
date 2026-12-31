use super::{after_cursor_result, is_prefix};

verus! {

pub open spec fn memory_tombstone_owner_result(
    stored: &str,
    caller: &str,
    result: Result<(), DocumentError>,
) -> bool {
    result == if stored@ == caller@ { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn memory_document_version_result(
    current: Option<(&str, u64)>,
    owner: &str,
    revision: u64,
    result: bool,
) -> bool {
    result == (current is Some
        && current->Some_0.0@ == owner@
        && current->Some_0.1 == revision)
}

pub open spec fn registered_subject_before(
    subjects: Seq<String>,
    subject: &str,
    end: int,
) -> bool {
    exists |index: int| 0 <= index < end && (#[trigger] subjects[index])@ == subject@
}

pub open spec fn memory_recipient_registered_result(
    subjects: Seq<String>,
    subject: &str,
    result: bool,
) -> bool {
    result == registered_subject_before(subjects, subject, subjects.len() as int)
}

pub open spec fn recipient_match_before(subject: Seq<u8>, query: Seq<u8>, end: int) -> bool {
    exists |offset: int| 0 <= offset < end && #[trigger] is_prefix(subject.skip(offset), query)
}

pub open spec fn memory_literal_contains_result(subject: Seq<u8>, query: Seq<u8>, result: bool) -> bool {
    result == recipient_match_before(subject, query, subject.len() - query.len() + 1)
}

pub open spec fn memory_blob_removal_result<T>(removed: Option<T>, result: BlobDeletion) -> bool {
    result == if removed is Some { BlobDeletion::Deleted } else { BlobDeletion::Absent }
}

pub open spec fn memory_new_document_result(live: bool, deleted: bool, result: bool) -> bool {
    result == (!live && !deleted)
}

pub open spec fn memory_blob_write_result(stored: Option<&[u8]>, requested: Seq<u8>, result: Result<(), DocumentError>) -> bool {
    result == if stored is None || stored->Some_0@ == requested { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn memory_blob_read_result<T>(stored: Option<T>, result: Result<T, DocumentError>) -> bool {
    result == match stored { Some(value) => Ok(value), None => Err(DocumentError::Unavailable) }
}

pub open spec fn memory_granted_before(shares: Seq<DocumentShare>, subject: &str, end: int) -> bool {
    exists |index: int| 0 <= index < end && (#[trigger] shares[index]).subject@ == subject@
}

pub open spec fn memory_listing_scope_result(owner: &str, shares: Seq<DocumentShare>, subject: &str, scope: Option<&str>, result: bool) -> bool {
    let owned = owner@ == subject@;
    let shared = memory_granted_before(shares, subject, shares.len() as int);
    result == if scope is Some && scope->Some_0@ == "owned"@ { owned }
        else if scope is Some && scope->Some_0@ == "shared"@ { !owned && shared }
        else { owned || shared }
}

pub open spec fn memory_listing_position_result(id: Seq<u8>, title: Seq<u8>, cursor: Option<&[u8]>, search: Option<&[u8]>, result: bool) -> bool {
    result == ((cursor is None || after_cursor_result(id, cursor->Some_0@, true))
        && (search is None || memory_literal_contains_result(title, search->Some_0@, true)))
}

pub open spec fn memory_blob_position_result(key: Seq<u8>, prefix: Seq<u8>, cursor: Option<&[u8]>, result: bool) -> bool {
    result == (is_prefix(key, prefix) && (cursor is None || after_cursor_result(key, cursor->Some_0@, true)))
}

}
