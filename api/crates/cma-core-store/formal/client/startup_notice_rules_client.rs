use cma_core_store::operation_rules::startup_notice_rules::*;
use vstd::prelude::*;

verus! {

pub fn notice_log() {
    let first = 41u16;
    let second = 42u16;
    let entries = [first, second];
    let kind = 70u32;
    let notice = NoticeLog {
        expected_agent: "agent", expected_digest: "digest",
        witness_digest: Some("digest"), witness_sequence: Some(8), log_head: 8,
        segmented: None, legacy: None, entry: None, entry_digest: None,
    };
    proof { reveal_strlit("agent"); reveal_strlit("digest"); }
    let initial = startup_notice_log_step(&notice);
    let empty = startup_notice_log_step(&NoticeLog { segmented: Some(Some(&[])), legacy: Some(Some(&first)), ..notice });
    assert(initial == NoticeLogStep::ReadSegments { after: 7, through: 8 } && empty is Refused); // checks startup_notice_log_rule with startup_notice_rules_client::notice_log in startup_notice_rules::notice_log_uses_only_the_first_exact_entry
    let needs_legacy = startup_notice_log_step(&NoticeLog { segmented: Some(None), ..notice });
    assert(needs_legacy == NoticeLogStep::ReadLegacy(8));
    let available = NoticeLog { segmented: Some(Some(&entries)), ..notice };
    let selected = startup_notice_log_step(&available);
    assert(selected == NoticeLogStep::Inspect(&first));
    let exact = NoticeLogEntry { agent: "agent", sequence: 8, sign_in_kind: Some(&kind) };
    let rehash = startup_notice_log_step(&NoticeLog { entry: Some(exact), ..available });
    assert(rehash == NoticeLogStep::Digest(&kind));
    let recorded = startup_notice_log_step(&NoticeLog { entry: Some(exact), entry_digest: Some("digest"), ..available });
    assert(recorded is Recorded);
}


pub fn notice_revision() {
    proof { reveal_strlit("operation"); }
    let result = startup_notice_revision("operation", 9, 16, 29);
    let limit = i64::MAX as u64;
    let full = startup_notice_revision("operation", 9, limit, limit + 1);
    assert((result matches NoticeRevision::Numbered { operation, origin, prior, revision, sequence } && operation@ == "operation"@ && origin == 9 && prior == 16 && revision == 17 && sequence == 30) && full is RevisionOverflow); // checks startup_notice_revision_rule with startup_notice_rules_client::notice_revision in startup_notice_rules::notice_revision_reports_numbering_failures_in_original_order
    let foreign = startup_notice_revision("operation", 9, limit + 1, limit);
    let bad_head = startup_notice_revision("operation", 9, 17, limit + 1);
    let full_head = startup_notice_revision("operation", 9, 17, limit);
    assert(foreign is InvalidPrior && bad_head is InvalidHead && full_head is SequenceOverflow);
}

pub fn an_open_notice_keeps_its_exact_saved_digest(expected: &str, foreign: &str)
    requires expected@ != foreign@,
{
    let exact = startup_notice_open_digest(Some(expected), expected);
    let other = startup_notice_open_digest(Some(foreign), expected);
    let absent = startup_notice_open_digest(None, expected);
    assert(exact && !other && !absent); // checks startup_notice_open_digest_rule with startup_notice_rules_client::an_open_notice_keeps_its_exact_saved_digest in startup_notice_rules::notice_digest_refuses_absent_or_foreign_text
}

pub fn an_existing_notice_matches_its_original_claim(operation: &str, revision: i64) {
    let present = startup_notice_claim_coordinate(NoticeClaimCoordinate::Operation { stored: Some(operation), expected: operation });
    let absent = startup_notice_claim_coordinate(NoticeClaimCoordinate::Operation { stored: None, expected: operation });
    let number = startup_notice_claim_coordinate(NoticeClaimCoordinate::Revision { stored: Some(revision), expected: revision });
    let other = startup_notice_claim_coordinate(NoticeClaimCoordinate::Revision { stored: Some(revision), expected: 7 });
    assert(present && !absent && number && (other == (revision == 7))); // checks startup_notice_claim_coordinate_rule with startup_notice_rules_client::an_existing_notice_matches_its_original_claim in startup_notice_rules::notice_claim_keeps_the_original_operation_and_revision
}

}
