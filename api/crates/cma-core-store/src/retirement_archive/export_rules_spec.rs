verus! {

pub open spec fn archive_historical_request_rule(operation: bool, request: bool, source: bool, same: bool) -> bool {
    same == (operation && request && source)
}

pub open spec fn archive_parent_rule(admitted: bool, pending: bool, check: ArchiveParentCheck) -> bool {
    &&& (check == ArchiveParentCheck::Source <==> !admitted)
    &&& (check == ArchiveParentCheck::Accepted <==> admitted && pending)
}

pub open spec fn archive_absent_collection_rule(optional: bool, present: bool, absent: bool) -> bool {
    absent == (optional && !present)
}

pub open spec fn archive_total_rule(documents: u64, bytes: u64, allowed: bool) -> bool {
    allowed == (documents <= 2_000_000 && bytes <= 34_359_738_368)
}

pub open spec fn archive_chunk_rule(held: usize, next: usize, full: bool) -> bool {
    full == (held > 0 && held + next > 4_194_304)
}

pub open spec fn archive_object_rule(bytes: u64, length: u64, content: bool, same: bool) -> bool {
    same == (bytes == length && content)
}

pub open spec fn archive_digest_rule(stored: &str, computed: &str, same: bool) -> bool {
    same == (stored@ == computed@)
}

pub open spec fn archive_document_rule(deleted: bool, version: Option<i64>, step: DocumentObjects) -> bool {
    &&& (step == DocumentObjects::None <==> deleted)
    &&& (step == DocumentObjects::Read <==> !deleted && version == Some(1i64))
}

}
