use cma_documents::rules::mongo_write::*;
use cma_documents::rules::{CommitAction, CommitState, DocumentError, DocumentView};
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

pub fn check_ready_ledger(ready: bool) {
    let actual = ready_ledger(ready);
    let accepted = ready_ledger(true);
    let refused = ready_ledger(false);
    assert((actual is Ok) == ready && accepted == Ok(()) && refused == Err(DocumentError::Unavailable)); // checks ready_ledger_result with mongo_write_client::check_ready_ledger in mongo_document_write_boundaries
}

pub fn check_deletion_obligation_revision(revision: u64) {
    let actual = deletion_obligation_revision(revision);
    let valid = deletion_obligation_revision(i64::MAX as u64);
    let overflow = deletion_obligation_revision(i64::MAX as u64 + 1);
    assert((actual is Ok) == (revision <= i64::MAX as u64) && (actual is Ok ==> actual->Ok_0 as int == revision as int) && valid == Ok(i64::MAX) && overflow == Err(DocumentError::Capacity)); // checks deletion_obligation_revision_result with mongo_write_client::check_deletion_obligation_revision in mongo_document_write_boundaries
}

pub fn check_publication_marker_write(row: u64) {
    let keep = publication_marker_write(Some((row, true)), false);
    let current = publication_marker_write(Some((row, false)), false);
    let fenced = publication_marker_write(Some((row, true)), true);
    let insert = publication_marker_write::<u64>(None, false);
    let absent = publication_marker_write::<u64>(None, true);
    assert(keep == Ok(MarkerWrite::Keep) && current == Ok(MarkerWrite::Publish(row)) && fenced == Ok(MarkerWrite::Publish(row)) && insert == Ok(MarkerWrite::InsertLegacy) && absent == Err(DocumentError::Corrupt)); // checks publication_marker_write_result with mongo_write_client::check_publication_marker_write in mongo_document_write_boundaries
}

}

verus! {

pub fn check_deletion_attempt_plan() {
    let plan = deletion_attempt_plan();
    let order = plan.attempts();
    let terminal = plan.exhausted();
    assert(order@ == seq![0u32, 1u32, 2u32, 3u32, 4u32] && terminal == DocumentError::Unavailable); // checks deletion_attempt_plan_result with mongo_write_client::check_deletion_attempt_plan in mongo_document_write_boundaries
}

pub fn check_grant_attempt_plan() {
    let plan = grant_attempt_plan();
    let order = plan.attempts();
    let terminal = plan.exhausted();
    assert(order@ == seq![0u32, 1u32, 2u32, 3u32, 4u32] && terminal == DocumentError::Conflict); // checks grant_attempt_plan_result with mongo_write_client::check_grant_attempt_plan in mongo_document_write_boundaries
}

pub fn check_source_commit_attempt_plan() {
    let plan = source_commit_attempt_plan();
    let order = plan.attempts();
    let terminal = plan.exhausted();
    assert(order@ == seq![0u32, 1u32, 2u32, 3u32, 4u32] && terminal == DocumentError::Unavailable); // checks source_commit_attempt_plan_result with mongo_write_client::check_source_commit_attempt_plan in mongo_document_write_boundaries
}

pub fn check_document_attempt_schedule() {
    let deletion = deletion_attempt_plan().attempts();
    let grant = grant_attempt_plan().attempts();
    let source_commit = source_commit_attempt_plan().attempts();
    let ghost expected = seq![0u32, 1u32, 2u32, 3u32, 4u32];
    assert(deletion@ == expected && grant@ == expected && source_commit@ == expected); // checks document_attempt_schedule_result with mongo_write_client::check_document_attempt_schedule in mongo_document_write_boundaries
}

pub fn check_document_attempt_exhaustion() {
    let deletion = deletion_attempt_plan().exhausted();
    let grant = grant_attempt_plan().exhausted();
    let source_commit = source_commit_attempt_plan().exhausted();
    assert(deletion == DocumentError::Unavailable && grant == DocumentError::Conflict && source_commit == DocumentError::Unavailable); // checks document_attempt_exhaustion_result with mongo_write_client::check_document_attempt_exhaustion in mongo_document_write_boundaries
}

pub fn check_deletion_owner_fence(owner: &str, observed: i64) {
    let plan = deletion_attempt_plan();
    let fence = plan.deletion_owner_fence(owner, observed);
    assert(fence.owner_hash@ == owner@ && fence.increment == 1 && fence.schema is None && fence.expected_fence == Some(observed)); // checks deletion_owner_fence_result with mongo_write_client::check_deletion_owner_fence in mongo_document_write_boundaries
}

pub fn check_publication_owner_fence(owner: &str) {
    let plan = source_commit_attempt_plan();
    let fence = plan.publication_owner_fence(owner);
    assert(fence.owner_hash@ == owner@ && fence.increment == 1 && fence.schema == Some(1) && fence.expected_fence is None); // checks publication_owner_fence_result with mongo_write_client::check_publication_owner_fence in mongo_document_write_boundaries
}

pub fn check_deletion_commit(state: CommitState) {
    let plan = deletion_attempt_plan();
    let actual = plan.deletion_commit(state);
    let unknown = plan.deletion_commit(CommitState::Unknown);
    let committed = plan.deletion_commit(CommitState::Committed);
    assert((actual == Ok(CommitAction::Reconcile)) == (state is Unknown) && (actual == Ok(CommitAction::Retry)) == (state is Retry) && unknown == Ok(CommitAction::Reconcile) && committed == Ok(CommitAction::Return(true))); // checks deletion_commit_result with mongo_write_client::check_deletion_commit in mongo_document_write_boundaries
}

pub fn check_grant_commit(unknown: bool, transient: bool) {
    let plan = grant_attempt_plan();
    let actual = plan.grant_commit(Some(GrantCommitFailure { unknown, transient }));
    let committed = plan.grant_commit(None);
    let both = plan.grant_commit(Some(GrantCommitFailure { unknown: true, transient: true }));
    assert((actual == Ok(None)) == (!unknown && transient) && (actual == Err(DocumentError::Unavailable)) == (unknown || !transient) && both == Err(DocumentError::Unavailable) && committed == Ok(Some(true))); // checks grant_commit_result with mongo_write_client::check_grant_commit in mongo_document_write_boundaries
}

pub fn check_source_commit_outcome(state: CommitState) {
    let plan = source_commit_attempt_plan();
    let actual = plan.source_commit_outcome(state);
    let unknown = plan.source_commit_outcome(CommitState::Unknown);
    let failed = plan.source_commit_outcome(CommitState::Failed);
    assert((actual == Ok(CommitAction::Reconcile)) == (state is Unknown) && (actual == Ok(CommitAction::Retry)) == (state is Retry) && unknown == Ok(CommitAction::Reconcile) && failed == Err(DocumentError::Unavailable)); // checks source_commit_outcome_result with mongo_write_client::check_source_commit_outcome in mongo_document_write_boundaries
}

pub fn check_tombstone_audit(pair: (u64, u64), exact: bool) {
    let audit = tombstone_audit(pair, exact);
    let good = tombstone_audit((17u64, 23u64), true);
    let corrupt = tombstone_audit((17u64, 23u64), false);
    assert((audit == Ok(Some(pair))) == exact && good == Ok(Some((17u64, 23u64))) && corrupt == Err(DocumentError::Corrupt)); // checks tombstone_audit_result with mongo_write_client::check_tombstone_audit in mongo_document_write_boundaries
}

pub fn check_deletion_after_owner(matched: u64, id: &str, owner: &str, revision: u64) {
    let stage = deletion_after_owner(matched, id, owner, revision);
    let refused = deletion_after_owner(0, "doc_one", "owner", 17);
    let ghost permits = (stage is Ok) == (matched == 1 && revision <= i64::MAX as u64);
    let ghost exact = stage is Ok ==> deletion_lookup_selection(stage->Ok_0).document@ == id@
        && deletion_lookup_selection(stage->Ok_0).owner@ == owner@ && deletion_lookup_selection(stage->Ok_0).expected_revision == revision as i64;
    assert(permits && exact && refused == Err(DocumentError::Conflict)); // checks deletion_after_owner_result with mongo_write_client::check_deletion_after_owner in mongo_document_write_boundaries
}

fn read_permit() -> (permit: DeletionLookup<'static>) {
    deletion_after_owner(1, "doc_one", "owner", 17).unwrap()
}

fn replace_permit() -> (permit: DeletionReplacement<'static>) {
    deletion_after_lookup(read_permit(), Some(3u64)).unwrap().0
}

fn insert_permit() -> (permit: DeletionObligation) {
    deletion_after_replacement(replace_permit(), 1).unwrap()
}

pub fn check_deletion_lookup_selection(document: &str, owner: &str, revision: u64)
    requires revision <= i64::MAX as u64,
{
    let lookup = deletion_after_owner(1, document, owner, revision).unwrap();
    let selected = lookup.selector();
    assert(selected.document@ == document@ && selected.owner@ == owner@ && selected.expected_revision == revision as i64); // checks deletion_lookup_selection_result with mongo_write_client::check_deletion_lookup_selection in mongo_document_write_boundaries
}

pub fn check_deletion_replacement_selection(document: &str, owner: &str, revision: u64)
    requires revision <= i64::MAX as u64,
{
    let lookup = deletion_after_owner(1, document, owner, revision).unwrap();
    let (replacement, _) = deletion_after_lookup(lookup, Some(23u64)).unwrap();
    let selected = replacement.selector();
    assert(selected.document@ == document@ && selected.owner@ == owner@ && selected.expected_revision == revision as i64); // checks deletion_replacement_selection_result with mongo_write_client::check_deletion_replacement_selection in mongo_document_write_boundaries
}

pub fn check_deletion_written() {
    let absent = deletion_after_lookup::<u64>(read_permit(), None).unwrap_err().applied();
    let missed = deletion_after_replacement(replace_permit(), 0).unwrap_err().applied();
    let inserted = deletion_after_insert::<u64>(insert_permit(), Ok(())).unwrap().applied();
    assert(!absent && !missed && inserted); // checks deletion_written_result with mongo_write_client::check_deletion_written in mongo_document_write_boundaries
}

pub fn check_grant_replacement_selection(document: &str, owner: &str, revision: i64) {
    let plan = document_cas(document, owner, revision);
    let replacement = grant_recipient_write(plan, false).unwrap();
    let selected = replacement.selector();
    assert(selected.document@ == document@ && selected.owner@ == owner@ && selected.expected_revision == revision); // checks grant_replacement_selection_result with mongo_write_client::check_grant_replacement_selection in mongo_document_write_boundaries
}

pub fn check_deletion_after_lookup(lookup: DeletionLookup<'_>, live: Option<u64>) {
    let ghost selector = deletion_lookup_selection(lookup);
    let stage = deletion_after_lookup(lookup, live);
    let absent = deletion_after_lookup::<u64>(read_permit(), None);
    let found = deletion_after_lookup(read_permit(), Some(41u64));
    let ghost orders = (stage is Ok) == (live is Some) && (stage is Err ==> !deletion_written(stage->Err_0))
        && (stage is Ok ==> stage->Ok_0.1 == live->Some_0 && deletion_replacement_selection(stage->Ok_0.0) == selector);
    assert(orders && absent is Err && !deletion_written(absent->Err_0) && found is Ok && found->Ok_0.1 == 41); // checks deletion_after_lookup_result with mongo_write_client::check_deletion_after_lookup in mongo_document_write_boundaries
}

pub fn check_deletion_after_replacement(replace: DeletionReplacement<'_>, matched: u64) {
    let stage = deletion_after_replacement(replace, matched);
    let miss = deletion_after_replacement(replace_permit(), 0);
    let applied = deletion_after_replacement(replace_permit(), 1);
    assert((stage is Ok) == (matched != 0) && (stage is Err ==> !deletion_written(stage->Err_0)) && miss is Err && !deletion_written(miss->Err_0) && applied is Ok); // checks deletion_after_replacement_result with mongo_write_client::check_deletion_after_replacement in mongo_document_write_boundaries
}

pub fn check_deletion_after_insert(permit: DeletionObligation, inserted: Result<(), u64>) {
    let write = deletion_after_insert(permit, inserted);
    let applied = deletion_after_insert::<u64>(insert_permit(), Ok(()));
    let failed = deletion_after_insert(insert_permit(), Err(27u64));
    assert((write is Ok) == (inserted is Ok) && (write is Ok ==> deletion_written(write->Ok_0)) && applied is Ok && deletion_written(applied->Ok_0) && failed == Err(27u64)); // checks deletion_after_insert_result with mongo_write_client::check_deletion_after_insert in mongo_document_write_boundaries
}

pub fn check_grant_recipient_write(plan: DocumentCas<'_>, erasing: bool) {
    let write = grant_recipient_write(plan, erasing);
    let refused = grant_recipient_write(document_cas("doc_one", "owner", 7), true);
    assert((write is Ok) == !erasing && (write is Ok ==> grant_replacement_selection(write->Ok_0) == plan) && (write == Err(DocumentError::ShareRecipientUnavailable)) == erasing && refused == Err(DocumentError::ShareRecipientUnavailable)); // checks grant_recipient_write_result with mongo_write_client::check_grant_recipient_write in mongo_document_write_boundaries
}


pub fn check_grant_replacement(permit: GrantReplacement<'_>, matched: u64) {
    let actual = grant_replacement(permit, matched);
    let retry = grant_recipient_write(document_cas("doc_one", "owner", 7), false).unwrap();
    let exact = grant_replacement(retry, 1);
    assert(actual == (matched == 1) && exact); // checks grant_replacement_result with mongo_write_client::check_grant_replacement in mongo_document_write_boundaries
}

pub fn check_publication_namespace(installed: bool, namespace: Option<&str>) {
    let selected = publication_namespace(installed, true, None, namespace);
    let recorded = publication_namespace(true, true, None, Some("bucket"));
    let corrupt = publication_namespace(false, true, None, Some("bucket"));
    let absent = publication_namespace(false, false, None, Some("bucket"));
    let missing = publication_namespace(false, true, Some(true), None);
    let ghost binding = if installed && namespace is Some {
        selected == Ok(namespace)
    } else if installed {
        selected == Err(DocumentError::Unavailable)
    } else {
        selected == Err(DocumentError::Corrupt)
    };
    assert(binding && recorded is Ok && recorded->Ok_0->Some_0@ == "bucket"@ && corrupt == Err(DocumentError::Corrupt) && absent == Ok(None) && missing == Err(DocumentError::Unavailable)); // checks publication_namespace_result with mongo_write_client::check_publication_namespace in mongo_document_write_boundaries
}

}
