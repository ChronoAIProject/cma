use cma_core_store::restart_acceptance_receipt::rules::*;
use vstd::prelude::*;

verus! {
    fn header(stored: Option<StoredKey>, schema: Option<i64>, fingerprint: Option<&[u8]>,
        claim: ReceiptKey, expected_schema: i64, expected_fingerprint: &[u8]) {
        let result = receipt_header(stored, schema, fingerprint, claim, expected_schema, expected_fingerprint);
        if let Header::ReadOutcome = result {
            assert(schema == Some(expected_schema));
            assert(fingerprint matches Some(bytes) && bytes@ == expected_fingerprint@);
            assert(stored matches Some(key) && key.subject matches Some(subject) && subject@ == claim.subject@);
        }
        let claim = ReceiptKey { subject: "owner", operation: "restart", key: "key" };
        let key = StoredKey { count: 3, subject: Some("owner"), operation: Some("restart"), key: Some("key") };
        let admitted = receipt_header(Some(key), Some(1), Some(&[12u8]), claim, 1, &[12u8]);
        assert(admitted == Header::ReadOutcome);
        let corrupt = receipt_header(Some(StoredKey { count: 4, ..key }), Some(1), Some(&[13u8]), claim, 1, &[12u8]);
        assert(corrupt == Header::Corrupt);
        let conflict = receipt_header(Some(key), Some(1), Some(&[13u8]), claim, 1, &[12u8]);
        assert(conflict == Header::Conflict); // checks restart_header_rule with restart_acceptance_receipt_client::header in restart_acceptance_receipt::receipt_refuses_bad_envelopes_before_reading_the_outcome
    }

    fn identity(stored: &str, expected: &str) {
        let result = replay_operation(stored, expected);
        assert(stored@ == expected@ ==> result);
        let accepted = replay_operation("operation-a", "operation-a");
        assert(accepted);
        proof { reveal_strlit("a"); reveal_strlit("b"); }
        let refused = replay_operation("a", "b");
        assert(!refused); // checks restart_operation_rule with restart_acceptance_receipt_client::identity in restart_acceptance_receipt::receipt_keeps_its_exact_stored_identity
    }

    fn historical(source: HistoricalSource) {
        let result = historical_source(source);
        if result {
            assert(source.fields == 7);
            assert(source.conversation matches Some(value) && value@.len() != 0);
            assert(source.workspace matches Some(revision) && revision > 0);
        }
        proof { reveal_strlit("conversation"); }
        let known = HistoricalSource {
            fields: 7, conversation: Some("conversation"), runtime: true, open: true, close: true,
            worktree: Some(1), workspace: Some(2), sandbox: Some(3),
        };
        let accepted = historical_source(known);
        assert(accepted);
        let refused = historical_source(HistoricalSource { sandbox: Some(0), ..known });
        assert(!refused); // checks restart_historical_source_rule with restart_acceptance_receipt_client::historical in restart_acceptance_receipt::historical_receipt_requires_exact_source_shape_and_positive_revisions
    }
}
