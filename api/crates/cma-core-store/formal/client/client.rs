mod command_authorization_audit_client;
mod command_bulk_reservation_client;
mod command_control_resources_client;
mod command_guild_turn_client;
mod command_interrupt_pickup_client;
mod command_lane_client;
mod command_lookup_client;
mod command_reconcile_heads_client;
mod command_records_client;
mod command_reservation_client;
mod command_reservation_fence_client;
mod command_review_page_client;
mod command_settlement_readback_client;
mod command_worker_claim_client;
mod control_publication_error_client;
mod control_retry_history_client;
mod conversation_admission_client;
mod conversation_capacity_prefix_client;
mod conversation_checkpoint_replay_client;
mod conversation_checkpoint_storage_client;
mod conversation_interrupt_timing_client;
mod conversation_message_store_client;
mod conversation_mutation_validation_client;
mod conversation_pending_approvals_client;
mod conversation_receipt_replay_client;
mod conversation_reopen_fence_client;
mod conversation_terminal_text_client;
mod direct_command_snapshot_client;
mod ended_interrupt_settlement_client;
mod legacy_command_reconciliation_client;
mod published_response_settlement_client;
mod queued_cancellation_apply_client;
mod queued_cancellation_fence_client;
mod queued_input_edit_client;
mod queued_interrupt_promotion_client;
mod reservation_snapshot_witnesses_client;
mod restart_acceptance_receipt_client;
mod restart_rollback_stop_client;
mod retirement_command_settlement_client;
mod segment_indexed_capture_client;
mod segment_indexed_turn_client;
mod segment_output_page_client;
mod segment_response_advance_client;
mod segment_response_boundary_client;
mod segment_response_suffix_client;
mod segment_response_window_client;
mod segment_source_points_client;
mod targeted_control_fence_client;
mod unclaimed_command_refusal_client;
mod undispatched_control_client;

use crate::rules::*;
use vstd::prelude::*;

verus! {
    fn archive_roots_require_each_primary_role_once() {
        let first = register_archive_root(EMPTY_ARCHIVE_ROOTS, "home", true, 1);
        assert(first.is_some());
        let home = first.unwrap();
        assert(home.home && !home.state && !home.transfer && !home.attachments);
        let duplicate = register_archive_root(home, "home", true, 2);
        assert(duplicate.is_none());
        let unpinned = register_archive_root(home, "state", true, 0);
        assert(unpinned.is_none());
        let relative = register_archive_root(home, "state", false, 2);
        assert(relative.is_none());
        let unknown = register_archive_root(home, "backup", true, 2);
        assert(unknown.is_none());

        let state = register_archive_root(home, "state", true, 2).unwrap();
        let with_attachments = register_archive_root(state, "attachments", true, 4).unwrap();
        let incomplete = archive_roots_complete(with_attachments);
        assert(!incomplete);
        let required = register_archive_root(state, "transfer", true, 3).unwrap();
        let complete = archive_roots_complete(required);
        assert(complete);
    }

    fn segment_positions_require_the_right_predecessor_shape() {
        let generic = segment_digest_shape(true, 32);
        let other_subtype = segment_digest_shape(false, 32);
        let short = segment_digest_shape(true, 31);
        let long = segment_digest_shape(true, 33);
        assert(generic && !other_subtype && !short && !long);

        let first = segment_predecessor(0, None);
        assert(first);
        let unexpected = segment_predecessor(0, Some(generic));
        assert(!unexpected);
        let successor = segment_predecessor(1, Some(generic));
        assert(successor);
        let missing = segment_predecessor(1, None);
        assert(!missing);
        let malformed = segment_predecessor(1, Some(other_subtype));
        assert(!malformed);
        let negative = segment_predecessor(-1, None);
        assert(!negative);
    }

    fn restore_verification_requires_the_recorded_manifest_generation(valid_digest: &[u8])
        requires lower_hex_rule(valid_digest@, true),
    {
        let manifest = ArchiveObjectIdentity {
            key: "manifest", generation: "original", digest: "manifest digest", bytes: 17,
        };
        let observed = ArchiveVerification {
            format: 1, payload_digest: "payload", operation: "operation", manifest,
            custody_digest: valid_digest, restore_digest: valid_digest,
        };
        let accepted = matches_archive_verification("operation", manifest, "payload", observed);
        assert(accepted);
        let other_generation = ArchiveObjectIdentity { generation: "different", ..manifest };
        let refused = matches_archive_verification("operation", other_generation, "payload", observed);
        assert(!refused);
    }

    fn exclusion_binds_the_original_request_and_preserves_root_errors(evidence_hash: &[u8])
        requires lower_hex_rule(evidence_hash@, true),
    {
        let request = ExclusionBinding {
            operation: "op", sandbox: "sandbox", source: "source", cohort: "cohort", home: "home",
            intent: "intent", epoch: 3,
        };
        let evidence = ExclusionEvidence {
            format: 1, qualified: 100, expires: 200, now: 199,
            writer_matrix: evidence_hash, provider_finality: evidence_hash, physical_fence: evidence_hash,
        };
        let accepted = matches_exclusion_receipt(request, request, evidence,
            || -> (result: Result<bool, u8>) ensures result == Ok(true) { Ok(true) });
        assert(accepted == Ok(true));
        let wrong_intent = ExclusionBinding { intent: "other", ..request };
        let refused = matches_exclusion_receipt(request, wrong_intent, evidence,
            || -> (result: Result<bool, u8>) ensures result == Ok(true) { Ok(true) });
        assert(refused == Ok(false));
        let root_error = matches_exclusion_receipt(request, wrong_intent, evidence,
            || -> (result: Result<bool, u8>) ensures result == Err(42u8) { Err(42u8) });
        assert(root_error == Err(42u8));
        let wrong_cohort = ExclusionBinding { cohort: "other", ..request };
        let refused_before_roots = matches_exclusion_receipt(request, wrong_cohort, evidence,
            || -> (result: Result<bool, u8>) requires false, ensures result == Ok(true) { Ok(true) });
        assert(refused_before_roots == Ok(false));
    }

    pub fn bounded_page() {
        let observed_1 = page_limit(0);
        assert(!observed_1);
        let observed_2 = page_limit(1);
        assert(observed_2);
        let observed_3 = page_limit(256);
        assert(observed_3);
        let observed_4 = page_limit(257);
        assert(!observed_4);
        let exact = page_addition(4_194_303, 1, 255, 256);
        assert(exact == Ok(4_194_304usize));
        let both_over = page_addition(4_194_304, 1, 256, 256);
        assert(both_over == Err(PageRefusal::Bytes));
        let rows_over = page_addition(4_194_303, 1, 256, 256);
        assert(rows_over == Err(PageRefusal::Rows));
    }

    pub fn segment_gap_and_prefix_reconciliation() {
        let observed_5 = consecutive(9, 10);
        assert(observed_5);
        let observed_6 = consecutive(9, 11);
        assert(!observed_6);
        let observed_7 = consecutive(i64::MAX, i64::MIN);
        assert(!observed_7);
        let observed_8 = exact_total(35, 19, 54);
        assert(observed_8);
        let observed_9 = exact_total(35, 19, 55);
        assert(!observed_9);
        let observed_10 = range_count(20, 29, 10);
        assert(observed_10);
        let observed_11 = range_count(20, 29, 9);
        assert(!observed_11);
        let observed_12 = range_count(2, i64::MIN, i64::MIN);
        assert(!observed_12);
    }

    pub fn next_segment_must_bind_identity_and_predecessor() {
        let end = SegmentEnd {
            agent: "agent-a", incarnation: "gen-a", ordinal: 3, last_sequence: 19, prefix_bytes: 100,
        };
        let gapped = SegmentStart {
            agent: "agent-a", incarnation: "gen-a", ordinal: 4, first_sequence: 21,
            segment_bytes: 15, prefix_bytes: 115,
        };
        let linked = segment_link(end, gapped, || -> (result: bool)
            requires false,
            ensures result == true,
        { true });
        assert(!linked);
    }

    pub fn exact_title_retry() {
        let observed_13 = title_eligible(false, None, 1);
        assert(observed_13);
        let observed_14 = title_eligible(false, Some(99), 98);
        assert(!observed_14);
        let observed_15 = title_eligible(false, Some(99), 99);
        assert(observed_15);
        let observed_16 = title_eligible(true, Some(0), 100);
        assert(!observed_16);
        let at_limit = title_attempts(3, 3);
        assert(at_limit == Some(3u32));
        let above_limit = title_attempts(4, 3);
        assert(above_limit == None);
        let negative = title_attempts(-1, 3);
        assert(negative == None);
    }

    pub fn retained_leaf_offsets_and_version_tags() {
        let last = leaf_window(1, 64);
        assert(last == Some((32usize, 64usize)));
        let absent = leaf_window(1, 63);
        assert(absent == None);
        let negative = leaf_window(-1, usize::MAX);
        assert(negative == None);
        let v2 = known_agent_version(Some(2));
        assert(v2);
        let future = known_agent_version(Some(3));
        assert(!future);
    }

    pub fn attempt_saturation() {
        let next = increment_attempt(4);
        assert(next == 5);
        let capped = increment_attempt(u32::MAX);
        assert(capped == u32::MAX);
    }

    pub fn retry_caps_even_with_jitter(attempt: u32, seed: u64)
        requires attempt > 0
    {
        let millis = admission_delay(attempt, seed);
        assert(5 <= millis && millis <= 111);
    }

    pub fn uncertain_commit_binds_its_readback() {
        let plan = commit_plan(CommitObservation::Ambiguous(Some(71u64)));
        assert(plan == CommitPlan::ReadSnapshotAt(71u64));
        let missing = commit_plan::<u64>(CommitObservation::Ambiguous(None));
        assert(missing == CommitPlan::Unknown);
        let expected = CommitReceipt { manifest: "manifest", custody: "custody", verification: "one" };
        let stale = CommitReceipt { manifest: "manifest", custody: "custody", verification: "two" };
        let missing = confirms_archive_commit(Some(expected), None);
        assert(!missing);
        let changed = confirms_archive_commit(Some(expected), Some(stale));
        assert(!changed);
        let identical = confirms_archive_commit(Some(expected), Some(expected));
        assert(identical);
        let not_required = confirms_archive_commit(None, None);
        assert(not_required);
    }

    pub fn terminal_epoch_and_release_window_boundaries() {
        let stale = failed_epoch_is_current(Some(8), 7);
        let active = failed_epoch_is_current(Some(8), 8);
        assert(!stale && active);
        let boundary = exclusion_window(100, 86_500, 100);
        let expired = exclusion_window(100, 200, 200);
        let too_long = exclusion_window(100, 86_501, 101);
        assert(boundary && !expired && !too_long);
    }

    pub fn no_unconfirmed_archive_release() {
        let no_authority = archive_without_gate(true);
        assert(no_authority == None);
        let unmarked = archive_without_gate(false);
        assert(unmarked == Some(false));
        let observed_19 = complete_census(3, 2, 2, true);
        assert(!observed_19);
        let observed_20 = complete_census(2, 2, 2, false);
        assert(!observed_20);
        let observed_21 = complete_census(2, 2, 2, true);
        assert(observed_21);
        let refused = finish_archive(Ok(()), || -> (reply: Result<(), u8>)
            ensures reply == Err(9u8),
        { Err(9u8) });
        assert(refused == Err(9u8));
    }

    pub fn receipt_does_not_verify_another_custody_record() {
        let expected = ReceiptFields { manifest: "manifest-a", custody: "custody-a" };
        let observed = ReceiptFields { manifest: "manifest-a", custody: "custody-b" };
        let accepted = archive_receipt_matches(expected, observed, || -> (matches: bool)
            requires false,
            ensures matches,
        { true });
        assert(!accepted);
        let verified = archive_receipt_matches(
            ReceiptFields { manifest: "manifest-a", custody: "custody-a" },
            ReceiptFields { manifest: "manifest-a", custody: "custody-a" },
            || -> (matches: bool)
            ensures matches,
        { true });
        assert(verified);
        let unverified = archive_receipt_matches(
            ReceiptFields { manifest: "manifest-a", custody: "custody-a" },
            ReceiptFields { manifest: "manifest-a", custody: "custody-a" },
            || -> (matches: bool)
            ensures !matches,
        { false });
        assert(!unverified);
    }

    pub fn historical_census_omits_only_canonical_empty_rows() {
        let previous: &[&str] = &["logs", "activity"];
        assert(previous@.len() == 2);
        assert(previous@[1]@ == "activity"@);
        assert forall |i: int| 0 <= i < previous@.len() implies previous@[i]@ != "activities"@ by {
            assert(i == 0 || i == 1);
        }
        let retained = namespace_in_census(previous, "activity");
        let foreign = namespace_in_census(previous, "activities");
        assert(retained && !foreign);

        let contains_documents = historical_namespace_compatible(false, 1, 0, true,
            || -> (canonical: bool) requires false, ensures canonical, { true });
        assert(!contains_documents);
        let contains_objects = historical_namespace_compatible(false, 0, 0, false,
            || -> (canonical: bool) ensures canonical, { true });
        assert(!contains_objects);
        let empty = historical_namespace_compatible(false, 0, 0, true,
            || -> (canonical: bool) ensures canonical, { true });
        assert(empty);
    }
}
