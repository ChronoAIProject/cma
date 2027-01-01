use cma_core_store::sandbox_storage::admission_replay::rules::{
    admitted_workspace_profile_digest, admitted_workspace_profile_identity, admission_insert_failure, admission_replay_event, admission_settings_failure,
    confirm_admission_event, confirm_admission_rows, decode_unique_replay, origin_query,
    prepared_machine_entry, prepared_refill_identity, sandbox_admission_attempt_available,
    sandbox_admission_retry_ms,
    replay_fingerprint, replay_lookup_plan, required_replay_filter, unique_candidate,
    AdmissionSettingsFailure, AmbiguousOrigin, ReplayDecodeError, ReplayOrigin,
};
use cma_core_store::sandbox_storage::admission_replay::rules::{
    stored_admission_metadata, AdmissionMetadata, StoredAdmissionFingerprint, StoredAdmissionName,
};
use cma_core_store::sandbox_storage::admission_replay::rules::{
    admission_event_confirmation_rule, admission_insert_failure_rule, admission_row_confirmation_rule, admission_settings_failure_rule,
    decode_unique_replay_rule, insert_failure_answers, selected_row_decodes, settings_failure_answers, stored_event_answers, stored_rows_answer,
};
use vstd::prelude::*;

verus! {
    pub fn linked_admitted_workspace_profile_identity(id: &str, revision: u32, other_id: &str, other_revision: u32) {
        let match_reference = admitted_workspace_profile_identity(id, revision, Some((other_id, other_revision)));
        let absent_reference = admitted_workspace_profile_identity(id, revision, None);
        let exact = admitted_workspace_profile_identity("profile-one", 7, Some(("profile-one", 7)));
        let wrong_revision = admitted_workspace_profile_identity("profile-one", 7, Some(("profile-one", 8)));
        let empty = admitted_workspace_profile_identity("", 7, None);
        proof {
            reveal_strlit("profile-one");
            reveal_strlit("");
        }
        let ghost result = match_reference == (id@.len() > 0 && revision > 0 && id@ == other_id@ && revision == other_revision)
            && absent_reference == (id@.len() > 0 && revision > 0)
            && exact && !wrong_revision && !empty;
        assert(result); // checks admitted_workspace_profile_identity_rule with admission_replay_client::linked_admitted_workspace_profile_identity in admission_replay::workspace_profile_readback_requires_the_original_revision_and_digest
    }

    pub fn linked_admitted_workspace_profile_digest(stored: &str, computed: &str) {
        let actual = admitted_workspace_profile_digest(stored, Some(computed));
        let matching = admitted_workspace_profile_digest("original", Some("original"));
        let different = admitted_workspace_profile_digest("original", Some("distinct"));
        let absent = admitted_workspace_profile_digest("original", None);
        proof {
            reveal_strlit("original");
            reveal_strlit("distinct");
        }
        assert(actual == (stored@ == computed@) && matching && !different && !absent); // checks admitted_workspace_profile_digest_rule with admission_replay_client::linked_admitted_workspace_profile_digest in admission_replay::workspace_profile_readback_requires_the_original_revision_and_digest
    }

    pub fn linked_stored_admission_metadata(selected_name: u32, retained_fingerprint: &str) {
        let durable = stored_admission_metadata(ReplayOrigin::Trigger("launch"),
            StoredAdmissionName::Value(selected_name), StoredAdmissionFingerprint::Text(retained_fingerprint));
        let explicit_null = stored_admission_metadata(ReplayOrigin::Manual,
            StoredAdmissionName::Null(51u32), StoredAdmissionFingerprint::Null);
        let missing = stored_admission_metadata::<u32>(ReplayOrigin::Lifecycle("operation"),
            StoredAdmissionName::Missing, StoredAdmissionFingerprint::Text("original"));
        let durable_null = stored_admission_metadata(ReplayOrigin::Lifecycle("operation"),
            StoredAdmissionName::Null(52u32), StoredAdmissionFingerprint::Text("original"));
        let wrong_fingerprint = stored_admission_metadata(ReplayOrigin::Trigger("launch"),
            StoredAdmissionName::Value(53u32), StoredAdmissionFingerprint::Other);
        let ghost exact = (&durable matches AdmissionMetadata::Durable { name, fingerprint }
                && *name == selected_name && fingerprint@ == retained_fingerprint@)
            && explicit_null is Manual && missing is Disagreement && wrong_fingerprint is Disagreement
            && (&durable_null matches AdmissionMetadata::Durable { name, fingerprint }
                && *name == 52 && fingerprint@ == "original"@);
        assert(exact); // checks stored_admission_metadata_rule with admission_replay_client::linked_stored_admission_metadata in admission_replay::stored_admission_metadata_keeps_missing_null_and_value_distinct
    }

    pub fn linked_sandbox_admission_attempt_available(failures: usize) {
        let available = sandbox_admission_attempt_available(failures);
        let last = sandbox_admission_attempt_available(31);
        let exhausted = sandbox_admission_attempt_available(32);
        assert(available == (failures <= 31) && last && !exhausted); // checks sandbox_admission_attempt_rule with admission_replay_client::linked_sandbox_admission_attempt_available in admission_replay::sandbox_admission_retry_stops_before_a_thirty_third_attempt
    }

    pub fn linked_sandbox_admission_retry_ms(attempt: usize, seed: u64) {
        let actual = sandbox_admission_retry_ms(attempt, seed);
        let shortest = sandbox_admission_retry_ms(0, 32);
        let longest = sandbox_admission_retry_ms(6, 31);
        let fifth = sandbox_admission_retry_ms(5, 64);
        proof { reveal_with_fuel(vstd::arithmetic::power::pow, 6); }
        let ghost exact = 1 <= actual && actual <= 63
            && (attempt >= 6 ==> actual as int == 32 + (seed % 32) as int)
            && shortest == 1 && longest == 63 && fifth == 16;
        assert(exact); // checks sandbox_admission_retry_delay_rule with admission_replay_client::linked_sandbox_admission_retry_ms in admission_replay::sandbox_admission_backoff_keeps_capped_delay_and_jitter
    }

    pub fn linked_prepared_refill_identity(operation_id: &str, sandbox_id: &str, outcome: &str) {
        let observed = prepared_refill_identity(Some(operation_id), sandbox_id, outcome);
        let hit = prepared_refill_identity(Some("op-one"), "sbx-one", "hit");
        let miss = prepared_refill_identity(Some("op-one"), "sbx-one", "miss");
        let manual = prepared_refill_identity(None, "sbx-one", "hit");
        proof {
            reveal_strlit("hit");
            reveal_strlit("miss");
        }
        let ghost exact = (outcome@ == "hit"@ ==> (&observed matches Some(identity)
                && identity.operation_id@ == operation_id@
                && identity.reservation_id@ == sandbox_id@ && identity.sandbox_id@ == sandbox_id@))
            && (outcome@ != "hit"@ ==> observed is None)
            && (&hit matches Some(identity) && identity.operation_id@ == "op-one"@
                && identity.reservation_id@ == "sbx-one"@ && identity.sandbox_id@ == "sbx-one"@)
            && miss is None && manual is None;
        assert(exact); // checks prepared_refill_identity_rule with admission_replay_client::linked_prepared_refill_identity in admission_replay::prepared_refill_keeps_the_lifecycle_operation_and_sandbox
    }

    pub fn linked_prepared_machine_entry(name: &str, value: &str) {
        let actual = prepared_machine_entry(name, value);
        let included = prepared_machine_entry("CMA_MACHINE_INCLUDED", "1");
        let disabled = prepared_machine_entry("CMA_MACHINE_INCLUDED", "0");
        let unrelated = prepared_machine_entry("OTHER", "1");
        proof {
            reveal_strlit("0");
            reveal_strlit("1");
            reveal_strlit("OTHER");
            reveal_strlit("CMA_MACHINE_INCLUDED");
        }
        assert(actual == (name@ == "CMA_MACHINE_INCLUDED"@ && value@ == "1"@) && included && !disabled && !unrelated); // checks prepared_machine_entry_rule with admission_replay_client::linked_prepared_machine_entry in admission_replay::prepared_refill_machine_flag_uses_exact_key_and_value
    }

    pub fn linked_admission_replay_event(replayed: &str, attempted: &str, event: u32) {
        let selected = admission_replay_event(replayed, Some((attempted, event)));
        let exact = admission_replay_event("sandbox-one", Some(("sandbox-one", 51u32)));
        let competing = admission_replay_event("sandbox-two", Some(("sandbox-one", 51u32)));
        let existing = admission_replay_event::<u32>("sandbox-one", None);
        proof {
            reveal_strlit("sandbox-one");
            reveal_strlit("sandbox-two");
        }
        let ghost result = (replayed@ == attempted@ ==> selected == Some(event))
            && (replayed@ != attempted@ ==> selected is None)
            && exact == Some(51) && competing is None && existing is None;
        assert(result); // checks admission_replay_event_rule with admission_replay_client::linked_admission_replay_event in admission_replay::unknown_admission_replay_checks_only_its_own_event
    }

    pub fn linked_confirm_admission_event(stored: u32, expected: u32) {
        let actual = confirm_admission_event(Some(&stored), &expected,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let exact = confirm_admission_event(Some(&51u32), &51,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let changed = confirm_admission_event(Some(&52u32), &51,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let absent = confirm_admission_event(None, &51u32,
            |_: &u32, _: &u32| -> bool requires false, { false });
        let ghost result = actual == (stored == expected) && exact && !changed && !absent;
        assert(result); // checks admission_event_confirmation_rule with admission_replay_client::linked_confirm_admission_event in admission_replay::unknown_admission_replay_checks_only_its_own_event
    }

    pub fn linked_confirm_admission_rows(stored_sandbox: u32, stored_event: u32) {
        let actual = confirm_admission_rows(Some(&stored_sandbox), &27,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b },
            Some(&stored_event), &51,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let exact = confirm_admission_rows(Some(&27u32), &27,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b },
            Some(&51u32), &51,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let missing_event = confirm_admission_rows(Some(&27u32), &27,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b },
            None, &51u32, |_: &u32, _: &u32| -> bool requires false, { false });
        let foreign = confirm_admission_rows(Some(&28u32), &27,
            |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b), { *a == *b },
            Some(&51u32), &51, |_: &u32, _: &u32| -> bool requires false, { true });
        let ghost result = actual == (stored_sandbox == 27 && stored_event == 51)
            && exact && !missing_event && !foreign;
        assert(result); // checks admission_row_confirmation_rule with admission_replay_client::linked_confirm_admission_rows in admission_replay::unknown_admission_without_replay_requires_both_original_rows
    }

    pub fn linked_admission_insert_failure(failure: u32) {
        let actual = admission_insert_failure(failure,
            |observed: &u32| -> (duplicate: bool) ensures duplicate == (*observed == 4),
            { *observed == 4 });
        let duplicate = admission_insert_failure(4u32,
            |observed: &u32| -> (duplicate: bool) ensures duplicate == (*observed == 4),
            { *observed == 4 });
        let other = admission_insert_failure(8u32,
            |observed: &u32| -> (duplicate: bool) ensures duplicate == (*observed == 4),
            { *observed == 4 });
        let ghost exact = actual == (if failure == 4 { Ok(()) } else { Err(failure) })
            && duplicate == Ok(()) && other == Err(8);
        assert(exact); // checks admission_insert_failure_rule with admission_replay_client::linked_admission_insert_failure in admission_replay::admission_write_failures_keep_distinct_duplicate_outcomes
    }

    pub fn linked_admission_settings_failure(failure: u32) {
        let actual = admission_settings_failure(Some(failure),
            |observed: &u32| -> (duplicate: bool) ensures duplicate == (*observed == 4),
            { *observed == 4 });
        let duplicate = admission_settings_failure(Some(4u32),
            |observed: &u32| -> (duplicate: bool) ensures duplicate == (*observed == 4),
            { *observed == 4 });
        let missing = admission_settings_failure(None,
            |_: &u32| -> bool requires false, { false });
        let ghost exact = (failure == 4 ==> actual == AdmissionSettingsFailure::Retry(failure))
            && (failure != 4 ==> actual == AdmissionSettingsFailure::Driver(failure))
            && duplicate == AdmissionSettingsFailure::Retry(4) && missing is Unreadable;
        assert(exact); // checks admission_settings_failure_rule with admission_replay_client::linked_admission_settings_failure in admission_replay::admission_write_failures_keep_distinct_duplicate_outcomes
    }

    pub fn linked_origin_query(owner: &str, id: &str) {
        let trigger = origin_query(owner, ReplayOrigin::Trigger(id));
        let lifecycle = origin_query("owner-one", ReplayOrigin::Lifecycle("operation-one"));
        let manual = origin_query("owner-one", ReplayOrigin::Manual);
        let ghost exact_result =
            (&trigger matches Some(plan) && plan.owner@ == owner@ && plan.id@ == id@
                && plan.kind@ == "trigger"@
                && plan.query_field@ == "origin_launch_id"@
                && plan.record_field@ == "record.origin.launch_id"@
                && plan.either@ == "$or"@
                && plan.query_owner@ == "owner"@ && plan.record_owner@ == "record.owner"@
                && plan.query_kind@ == "origin_type"@ && plan.record_kind@ == "record.origin.type"@)
            && (&lifecycle matches Some(plan) && plan.owner@ == "owner-one"@
                && plan.id@ == "operation-one"@ && plan.kind@ == "lifecycle"@
                && plan.query_field@ == "origin_operation_id"@
                && plan.record_field@ == "record.origin.operation_id"@
                && plan.either@ == "$or"@
                && plan.query_owner@ == "owner"@ && plan.record_owner@ == "record.owner"@
                && plan.query_kind@ == "origin_type"@ && plan.record_kind@ == "record.origin.type"@)
            && (manual is None);
        assert(exact_result); // checks origin_query_rule with admission_replay_client::linked_origin_query in admission_replay::replay_filter_keeps_owner_and_both_stored_origin_paths
    }

    pub fn linked_unique_candidate(rows: &[u32]) {
        let actual = unique_candidate(rows);
        let one = unique_candidate(&[97u32]);
        let duplicate = unique_candidate(&[97u32, 98u32]);
        let empty = unique_candidate::<u32>(&[]);
        let ghost exact_result =
            (rows@.len() == 1 ==> (actual matches Ok(Some(row)) && *row == rows@[0]))
            && (one matches Ok(Some(row)) && *row == 97)
            && (duplicate is Err) && empty == Ok(None);
        assert(exact_result); // checks unique_candidate_rule with admission_replay_client::linked_unique_candidate in admission_replay::replay_refuses_ambiguity_before_decoding
    }

    pub fn linked_replay_fingerprint(stored: &str, requested: &str, sandbox: u64) {
        let result = replay_fingerprint(stored, requested, sandbox);
        let exact = replay_fingerprint("original", "original", 27u64);
        let changed = replay_fingerprint("original", "alternat", 27u64);
        proof {
            reveal_strlit("original");
            reveal_strlit("alternat");
        }
        let ghost exact_result =
            ((result is None) <==> stored@ != requested@)
            && (result matches Some(value) ==> value == sandbox)
            && exact == Some(27) && (changed is None);
        assert(exact_result); // checks replay_fingerprint_rule with admission_replay_client::linked_replay_fingerprint in admission_replay::replay_accepts_only_the_exact_fingerprint_and_keeps_the_original_row
    }

    pub fn linked_decode_unique_replay(value: u32) {
        let none = decode_unique_replay(Ok(None),
            |row: u32| -> (output: Result<u32, u32>) requires false, ensures output == Ok(row), { Ok(row) });
        let many = decode_unique_replay(Err(AmbiguousOrigin),
            |row: u32| -> (output: Result<u32, u32>) requires false, ensures output == Ok(row), { Ok(row) });
        let retained = decode_unique_replay(Ok(Some(value)),
            |row: u32| -> (output: Result<u32, u32>) ensures output == Ok(row), { Ok(row) });
        let rejected = decode_unique_replay(Ok(Some(37u32)),
            |row: u32| -> (output: Result<u32, u32>) ensures output == Err(row), { Err(row) });
        assert(none == Ok(None) && many == Err(ReplayDecodeError::Ambiguous) && retained == Ok(Some(value)) && rejected == Err(ReplayDecodeError::Decode(37))); // checks decode_unique_replay_rule with admission_replay_client::linked_decode_unique_replay in admission_replay::replay_decoder_preserves_selected_success_and_error
    }

    pub fn linked_replay_lookup_plan(filter: u32) {
        let plan = replay_lookup_plan(filter);
        let example = replay_lookup_plan(37u32);
        assert(plan.0 == filter && plan.1 == 2 && example == (37u32, 2i64)); // checks replay_lookup_plan_rule with admission_replay_client::linked_replay_lookup_plan in admission_replay::cursor_keeps_the_exact_filter_and_allows_duplicate_detection
    }

    pub fn linked_required_replay_filter(filter: u32) {
        let kept = required_replay_filter(Some(filter));
        let matched = required_replay_filter(Some(37u32));
        let manual = required_replay_filter::<u32>(None);
        let ghost exact = kept == Ok(filter) && matched == Ok(37)
            && (manual matches Err(reason) && reason@ == "manual origin has no replay identity"@);
        assert(exact); // checks required_replay_filter_rule with admission_replay_client::linked_required_replay_filter in admission_replay::only_a_durable_origin_has_an_explicit_replay_filter
    }

    /// The same candidate has one result, an error included.
    proof fn a_replay_has_one_result<T, R, E, F: FnOnce(T) -> Result<R, E>>(
        candidate: Result<Option<T>, AmbiguousOrigin>, decode: F, one: Result<Option<R>, ReplayDecodeError<E>>, other: Result<Option<R>, ReplayDecodeError<E>>,
    )
        requires
            selected_row_decodes(candidate, decode),
            decode_unique_replay_rule(candidate, decode, one),
            decode_unique_replay_rule(candidate, decode, other),
        ensures
            one == other,
    {
    }

    /// The same driver error has one result.
    proof fn an_insert_failure_has_one_result<E, F: FnOnce(&E) -> bool>(
        error: E, duplicate_key: F, one: Result<(), E>, other: Result<(), E>,
    )
        requires
            insert_failure_answers(error, duplicate_key),
            admission_insert_failure_rule(error, duplicate_key, one),
            admission_insert_failure_rule(error, duplicate_key, other),
        ensures
            one == other,
    {
    }

    /// The same settings failure has one result.
    proof fn a_settings_failure_has_one_result<E, F: FnOnce(&E) -> bool>(
        driver: Option<E>, duplicate_key: F, one: AdmissionSettingsFailure<E>, other: AdmissionSettingsFailure<E>,
    )
        requires
            settings_failure_answers(driver, duplicate_key),
            admission_settings_failure_rule(driver, duplicate_key, one),
            admission_settings_failure_rule(driver, duplicate_key, other),
        ensures
            one == other,
    {
    }

    /// The same stored event has one answer.
    proof fn an_event_has_one_confirmation<E, F: FnOnce(&E, &E) -> bool>(
        stored: Option<&E>, expected: &E, same_event: F, one: bool, other: bool,
    )
        requires
            stored_event_answers(stored, expected, same_event),
            admission_event_confirmation_rule(stored, expected, same_event, one),
            admission_event_confirmation_rule(stored, expected, same_event, other),
        ensures
            one == other,
    {
    }

    /// The same two stored rows have one answer.
    proof fn two_rows_have_one_confirmation<S, E, F: FnOnce(&S, &S) -> bool, G: FnOnce(&E, &E) -> bool>(
        stored_sandbox: Option<&S>, expected_sandbox: &S, same_sandbox: F, stored_event: Option<&E>, expected_event: &E, same_event: G, one: bool, other: bool,
    )
        requires
            stored_rows_answer(stored_sandbox, expected_sandbox, same_sandbox, stored_event, expected_event, same_event),
            admission_row_confirmation_rule(stored_sandbox, expected_sandbox, same_sandbox, stored_event, expected_event, same_event, one),
            admission_row_confirmation_rule(stored_sandbox, expected_sandbox, same_sandbox, stored_event, expected_event, same_event, other),
        ensures
            one == other,
    {
    }
}
