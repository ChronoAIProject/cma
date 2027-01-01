use cma_core_store::sandbox_storage::event_rules::{confirm_snapshot_event, SnapshotEventConflict};
use cma_core_store::sandbox_storage::event_rules::{
    renewal_notice, sandbox_event_identity_matches, sandbox_retry_cursor, stored_renewal,
    CredentialEvent, RenewalMarker, StoredRenewal,
};
use cma_core_store::sandbox_storage::event_rules::{snapshot_event_answers, snapshot_event_confirmation_rule};
use vstd::prelude::*;

verus! {
    pub fn linked_snapshot_event_confirmation(stored: u32, expected: u32) {
        let actual = confirm_snapshot_event(Some(stored), &expected,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let matching = confirm_snapshot_event(Some(51u32), &51,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let changed = confirm_snapshot_event(Some(52u32), &51,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let absent = confirm_snapshot_event(None, &51u32,
            |_: &u32, _: &u32| -> bool requires false, { false });
        let ghost exact = (stored == expected ==> actual == Ok(Some(stored)))
            && (stored != expected ==> actual == Err(SnapshotEventConflict))
            && matching == Ok(Some(51)) && changed == Err(SnapshotEventConflict) && absent == Ok(None);
        assert(exact); // checks snapshot_event_confirmation_rule with sandbox_events_client::linked_snapshot_event_confirmation in sandbox_event_storage::snapshot_confirmation_distinguishes_missing_and_conflicting_events
    }

    pub fn linked_renewal_notice(generation: u64) {
        let notice = renewal_notice(CredentialEvent::RenewalApprovalRequired(generation));
        let change = renewal_notice(CredentialEvent::Changed(generation));
        let other = renewal_notice(CredentialEvent::Other);
        assert(notice == Some(generation) && change is None && other is None); // checks renewal_notice_rule with sandbox_events_client::linked_renewal_notice in sandbox_event_storage::credential_renewal_event_preserves_the_legacy_record_and_checks_its_marker
    }

    pub fn linked_stored_renewal(generation: u64, event: CredentialEvent) {
        let changed = CredentialEvent::Changed(generation);
        let unmarked = stored_renewal(RenewalMarker::Missing, event);
        let marked = stored_renewal(RenewalMarker::Set, changed);
        let invalid = stored_renewal(RenewalMarker::Invalid, changed);
        let other = stored_renewal(RenewalMarker::Invalid, CredentialEvent::Other);
        let twice = stored_renewal(
            RenewalMarker::Set, CredentialEvent::RenewalApprovalRequired(generation),
        );
        assert(unmarked is Original && marked == StoredRenewal::ApprovalRequired(generation) && invalid is WrongMarker && other is WrongEvent && twice is WrongEvent); // checks stored_renewal_rule with sandbox_events_client::linked_stored_renewal in sandbox_event_storage::credential_renewal_event_preserves_the_legacy_record_and_checks_its_marker
    }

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

    /// The same stored event has one result.
    proof fn a_snapshot_event_has_one_result<T, F: FnOnce(&T, &T) -> bool>(
        stored: Option<T>, expected: &T, same_event: F, one: Result<Option<T>, SnapshotEventConflict>, other: Result<Option<T>, SnapshotEventConflict>,
    )
        requires
            snapshot_event_answers(stored, expected, same_event),
            snapshot_event_confirmation_rule(stored, expected, same_event, one),
            snapshot_event_confirmation_rule(stored, expected, same_event, other),
        ensures
            one == other,
    {
    }
}
