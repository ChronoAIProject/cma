use cma_core_store::sandbox_storage::event_rules::{
    sandbox_event_identity_matches, sandbox_retry_cursor,
};
use vstd::prelude::*;

verus! {
    pub fn linked_sandbox_event_identity(
        row: (Option<&str>, Option<&str>, Option<i64>), event: (&str, &str, i64),
    ) {
        let accepted = sandbox_event_identity_matches(row, event);
        let exact = sandbox_event_identity_matches(
            (Some("sbx:01"), Some("sbx"), Some(1)), ("sbx:01", "sbx", 1),
        );
        let wrong_sandbox = sandbox_event_identity_matches(
            (Some("sbx:01"), Some("other"), Some(1)), ("sbx:01", "sbx", 1),
        );
        let missing_sequence = sandbox_event_identity_matches(
            (Some("sbx:01"), Some("sbx"), None), ("sbx:01", "sbx", 1),
        );
        assert((accepted ==> row.2 == Some(event.2)) && exact && !wrong_sandbox && !missing_sequence); // checks sandbox_event_identity_rule with sandbox_events_client::linked_sandbox_event_identity in sandbox_event_storage::sandbox_event_bson_requires_exact_identity_and_signed_sequence
    }

    pub fn linked_sandbox_retry_cursor(progress: Option<u64>) {
        let cursor = sandbox_retry_cursor(progress);
        let empty = sandbox_retry_cursor(None);
        let seen = sandbox_retry_cursor(Some(4));
        assert((progress matches Some(sequence) ==> cursor == sequence) && empty == 0 && seen == 4); // checks sandbox_retry_cursor_rule with sandbox_events_client::linked_sandbox_retry_cursor in sandbox_event_storage::sandbox_retry_cursor_uses_latest_progress_or_zero
    }
}
