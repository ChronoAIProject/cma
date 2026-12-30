use cma_core_store::restart_acceptance_receipt::rules::*;
use vstd::prelude::*;

verus! {
    fn header(key: bool, schema: Option<i64>, expected_schema: i64, fingerprint: Option<bool>) {
        let admitted = receipt_header(true, Some(1), 1, Some(true));
        assert(admitted == Header::ReadOutcome); // checks restart_header_rule with restart_acceptance_receipt_client::header in restart_acceptance_receipt::receipt_refuses_bad_envelopes_before_reading_the_outcome
        let corrupt = receipt_header(false, Some(1), 1, Some(false));
        assert(corrupt == Header::Corrupt);
        let conflict = receipt_header(true, Some(1), 1, Some(false));
        assert(conflict == Header::Conflict);
        let result = receipt_header(key, schema, expected_schema, fingerprint);
        assert((result == Header::ReadOutcome) <==> key && schema == Some(expected_schema) && fingerprint == Some(true));
        assert((result == Header::Conflict) <==> key && schema == Some(expected_schema) && fingerprint == Some(false));
    }

    fn identity(stored: &str, expected: &str) {
        proof! { reveal_strlit("operation-a"); reveal_strlit("operation-b"); }
        let accepted = replay_operation("operation-a", "operation-a");
        assert(accepted); // checks restart_operation_rule with restart_acceptance_receipt_client::identity in restart_acceptance_receipt::receipt_keeps_its_exact_stored_identity
        let refused = replay_operation("operation-a", "operation-b");
        assert(!refused);
        let result = replay_operation(stored, expected);
        assert(result <==> stored@ == expected@);
    }

    fn historical(source: HistoricalSource) {
        let known = HistoricalSource {
            fields: 7, conversation: true, runtime: true, open: true, close: true,
            worktree: Some(1), workspace: Some(2), sandbox: Some(3),
        };
        let refused = historical_source(HistoricalSource {sandbox: Some(0), ..known});
        assert(!refused); // checks restart_historical_source_rule with restart_acceptance_receipt_client::historical in restart_acceptance_receipt::historical_receipt_requires_exact_source_shape_and_positive_revisions
        let accepted = historical_source(known);
        assert(accepted);
        let result = historical_source(source);
        if result {
            assert(source.fields == 7 && source.conversation && source.runtime && source.open && source.close);
            assert(source.worktree.is_some() && source.worktree.unwrap() > 0);
            assert(source.workspace.is_some() && source.workspace.unwrap() > 0);
            assert(source.sandbox.is_some() && source.sandbox.unwrap() > 0);
        }
    }
}
