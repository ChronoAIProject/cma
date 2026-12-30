use cma_documents::rules::mongo_write::*;
use cma_documents::rules::{DocumentError, DocumentView};
use vstd::prelude::*;

verus! {

pub fn check_document_attempts() {
    let output = document_attempts();
    assert(output@ == seq![0u32, 1u32, 2u32, 3u32, 4u32]); // checks document_attempts_result with mongo_write_client::check_document_attempts in mongo_document_write_boundaries
}

pub fn check_write_failure(error: DocumentError) {
    let retry = write_failure(WriteFailure::Driver { confirmed_retry: true });
    let refuse = write_failure(WriteFailure::Driver { confirmed_retry: false });
    let domain = write_failure(WriteFailure::Domain(error));
    assert(retry == Ok(()) && refuse == Err(DocumentError::Unavailable) && domain == Err(error)); // checks write_failure_result with mongo_write_client::check_write_failure in mongo_document_write_boundaries
}

pub fn check_document_write_action(edited: bool, error: DocumentError) {
    let staged = document_write_action(Ok(edited));
    let forced = document_write_action(Err(WriteFailure::Driver { confirmed_retry: true }));
    let driver = document_write_action(Err(WriteFailure::Driver { confirmed_retry: false }));
    let refused = document_write_action(Err(WriteFailure::Domain(error)));
    let ghost stages = (staged is Commit) == edited && (!edited ==> staged == DocumentWriteAction::AbortAndReturn(Ok(false)));
    let ghost failures = forced is AbortAndRetry && driver == DocumentWriteAction::AbortAndReturn(Err(DocumentError::Unavailable))
        && refused == DocumentWriteAction::AbortAndReturn(Err(error));
    assert(stages && failures); // checks document_write_action_result with mongo_write_client::check_document_write_action in mongo_document_write_boundaries
}

pub fn check_document_cas(document: &str, owner: &str, revision: i64) {
    let selected = document_cas(document, owner, revision);
    let example = document_cas("one", "alice", 7);
    let ghost pinned = selected.document@ == document@ && selected.owner@ == owner@ && selected.expected_revision == revision;
    let ghost sample = example.document@ == "one"@ && example.owner@ == "alice"@ && example.expected_revision == 7;
    assert(pinned && sample); // checks document_cas_result with mongo_write_client::check_document_cas in mongo_document_write_boundaries
}

pub fn check_owner_fence(owner: &str, fence: i64) {
    let deletion = owner_fence(owner, OwnerFenceGuard::Deletion(fence));
    let publication = owner_fence("alice", OwnerFenceGuard::Publication);
    let settlement = owner_fence(owner, OwnerFenceGuard::Settlement);
    let ghost deletion_bound = deletion.owner_hash@ == owner@ && deletion.expected_fence == Some(fence)
        && deletion.schema is None && deletion.increment == 1;
    let ghost publication_bound = publication.owner_hash@ == "alice"@ && publication.schema == Some(1)
        && publication.expected_fence is None && publication.increment == 1;
    assert(deletion_bound && publication_bound && settlement.schema is None && settlement.expected_fence is None && settlement.owner_hash@ == owner@ && settlement.increment == 1); // checks owner_fence_result with mongo_write_client::check_owner_fence in mongo_document_write_boundaries
}

pub fn check_tombstone_version(version: Option<i64>) {
    let selected = tombstone_version(version);
    let retained = tombstone_version(Some(2));
    let old = tombstone_version(Some(1));
    let absent = tombstone_version(None);
    assert(selected == (version == Some(2)) && retained && !old && !absent); // checks tombstone_version_result with mongo_write_client::check_tombstone_version in mongo_document_write_boundaries
}

pub fn check_publication_binding(namespace: bool, present: bool, flag: Option<bool>) {
    let selected = publication_binding(namespace, present, flag);
    let binding = publication_binding(true, true, None);
    let corrupt = publication_binding(false, true, None);
    let absent = publication_binding(false, false, None);
    let ghost requires_binding = (selected == Ok(true)) == (namespace || present && flag == Some(true));
    assert(requires_binding && binding == Ok(true) && corrupt == Err(DocumentError::Corrupt) && absent == Ok(false)); // checks publication_binding_result with mongo_write_client::check_publication_binding in mongo_document_write_boundaries
}

pub fn check_missing_source_marker(fenced: bool) {
    let selected = missing_source_marker(fenced);
    let legacy = missing_source_marker(false);
    let must_exist = missing_source_marker(true);
    assert((selected == Ok(())) == !fenced && legacy == Ok(()) && must_exist == Err(DocumentError::Corrupt)); // checks missing_source_marker_result with mongo_write_client::check_missing_source_marker in mongo_document_write_boundaries
}

pub fn check_grant_selector(metadata: &DocumentView, revision: u64, recipient: &str) {
    let result = grant_selector(metadata, revision, recipient);
    let valid = grant_selector(metadata, 7, "recipient");
    let invalid = grant_selector(metadata, i64::MAX as u64 + 1, "recipient");
    let ghost bound = result is Ok ==> result->Ok_0.document.document@ == metadata.id@
        && result->Ok_0.document.owner@ == metadata.owner_subject@
        && result->Ok_0.document.expected_revision as int == revision as int
        && result->Ok_0.recipient@ == recipient@;
    assert(bound && valid is Ok && valid->Ok_0.recipient@ == "recipient"@ && valid->Ok_0.document.expected_revision == 7 && invalid == Err(DocumentError::Corrupt)); // checks grant_selector_result with mongo_write_client::check_grant_selector in mongo_document_write_boundaries
}

}
