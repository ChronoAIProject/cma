mod rules_answers_client;
mod current_publication_client;
mod segment_readback_client;
mod stale_turn_client;
mod settled_rollback_client;
mod legacy_work_step_client;
mod checkpoint_capture_client;
mod initial_worktree_claim_client;
mod child_writer_claim_diagnostics_client;
mod settled_rollback_finality_client;
mod active_certificate_rules_client;
mod agent_access_query_client;
mod agent_access_requests_client;
mod agent_access_validation_client;
mod agent_log_point_rules_client;
mod agent_restart_receipt_client;
mod agent_worker_capacity_client;
mod connection_recovery_activity_client;
mod agent_log_adoption_pressure_client;
mod agent_log_append_client;
mod agent_log_codec_key_client;
mod agent_log_codec_turn_client;
mod agent_log_codec_historical_client;
mod agent_log_evidence_client;
mod agent_log_read_plan_client;
mod preview_budget_client;
mod agent_log_projection_identity_client;
mod agent_log_projection_point_client;
mod agent_log_creation_metadata_client;
mod agent_log_seal_metadata_client;
mod agent_log_metadata_client;
mod agent_log_metadata_point_client;
mod agent_log_head_metadata_client;
mod agent_log_segment_source_client;
mod agent_log_segment_range_client;
mod agent_log_segment_scan_client;
mod agent_log_segment_routing_client;
mod agent_log_capture_legacy_client;
mod agent_log_capture_points_client;
mod agent_log_capture_tail_client;
mod agent_log_legacy_preview_client;
mod agent_log_legacy_suffix_client;
mod agent_log_publication_record_client;
mod agent_log_reader_rules_client;
mod command_control_resources_client;
mod agent_log_transcript_header_client;
mod agent_log_transcript_messages_client;
mod agent_log_transcript_points_client;
mod checkpoint_receipt_client;
mod command_review_bounds_client;
mod conversation_capacity_prefix_client;
mod conversation_checkpoint_storage_client;
mod conversation_interrupt_timing_client;
mod conversation_pending_approvals_client;
mod conversation_receipt_replay_client;
mod conversation_reopen_fence_client;
mod conversation_terminal_text_client;
mod create_rollback_client;
mod creation_evidence_client;
mod executing_home_recovery_client;
mod guarded_schema_client;
mod creation_expiry_client;
mod creation_settlement_client;
mod creation_startup_client;
mod retirement_log_tail_client;
mod legacy_reuse_lifecycle_client;
mod legacy_sandbox_client;
mod lifecycle_cleanup_client;
mod lifecycle_publication_client;
mod outbox_debt_state_client;
mod pool_claim_parent_client;
mod reconcile_head_lookup_client;
mod reconciliation_filter_client;
mod reconciliation_park_client;
mod reconciliation_reason_client;
mod sandbox_colors_client;
mod sandbox_events_client;
mod sandbox_transaction_validation_client;
mod segment_indexed_capture_client;
mod segment_indexed_turn_client;
mod segment_output_page_client;
mod segment_response_advance_client;
mod segment_response_boundary_client;
mod segment_response_client;
mod segment_response_suffix_client;
mod segment_response_window_client;
mod segment_source_points_client;
mod agent_titles_client;
mod title_mutation_client;
mod workspace_worker_store_client;
mod worktrees_client;

use cma_core_store::rules::*;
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
        assert(unpinned.is_none()); // checks archive_root_registration as archive-root-registration with archive_roots_require_each_primary_role_once in archive_request_requires_unique_pinned_primary_roots
        let relative = register_archive_root(home, "state", false, 2);
        assert(relative.is_none());
        let unknown = register_archive_root(home, "backup", true, 2);
        assert(unknown.is_none());

        let state = register_archive_root(home, "state", true, 2).unwrap();
        let with_attachments = register_archive_root(state, "attachments", true, 4).unwrap();
        let incomplete = archive_roots_complete(with_attachments);
        assert(!incomplete); // checks archive_roots_complete_rule as archive-root-completeness with archive_roots_require_each_primary_role_once in archive_request_requires_unique_pinned_primary_roots
        let required = register_archive_root(state, "transfer", true, 3).unwrap();
        let complete = archive_roots_complete(required);
        assert(complete);
    }

    fn segment_positions_require_the_right_predecessor_shape() {
        let generic = segment_digest_shape(true, 32);
        let other_subtype = segment_digest_shape(false, 32);
        let short = segment_digest_shape(true, 31);
        let long = segment_digest_shape(true, 33);
        assert(generic && !other_subtype && !short && !long); // checks segment_digest_shape_rule as segment-digest-subtype-binding with segment_positions_require_the_right_predecessor_shape in segment_head_accepts_only_the_predecessor_shape_for_its_ordinal

        let first = segment_predecessor(0, None);
        assert(first);
        let unexpected = segment_predecessor(0, Some(generic));
        assert(!unexpected); // checks segment_predecessor_rule as segment-shape-first-predecessor-binding with segment_positions_require_the_right_predecessor_shape in segment_head_accepts_only_the_predecessor_shape_for_its_ordinal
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
        requires valid_digest@.len() == 64,
            forall |i: int| 0 <= i < 64 ==> (48 <= #[trigger] valid_digest@[i] <= 57 || 97 <= valid_digest@[i] <= 102),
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
        assert(!refused); // checks archive_verification_rule as verification-generation-binding with restore_verification_requires_the_recorded_manifest_generation in archive_release_requires_source_and_the_exact_verification_receipt
    }

    fn exclusion_binds_the_original_request_and_preserves_root_errors(evidence_hash: &[u8])
        requires evidence_hash@.len() == 64,
            forall |i: int| 0 <= i < 64 ==> (48 <= #[trigger] evidence_hash@[i] <= 57 || 97 <= evidence_hash@[i] <= 102),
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
        assert(refused == Ok(false)); // checks exclusion_receipt_rule as exclusion-intent-binding with exclusion_binds_the_original_request_and_preserves_root_errors in exclusion_receipt_requires_the_original_roots_and_all_authority_fields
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
        assert(observed_3); // checks page_limit_rule as page-limit with bounded_page in transaction_page_reports_exact_limits_and_driver_errors
        let observed_4 = page_limit(257);
        assert(!observed_4);
        let exact = page_addition(4_194_303, 1, 255, 256);
        assert(exact == Ok(4_194_304usize)); // checks page_addition_rule as page-accepted-total with bounded_page in transaction_page_reports_exact_limits_and_driver_errors
        let both_over = page_addition(4_194_304, 1, 256, 256);
        assert(both_over == Err(PageRefusal::Bytes));
        let rows_over = page_addition(4_194_303, 1, 256, 256);
        assert(rows_over == Err(PageRefusal::Rows));
    }

    pub fn segment_gap_and_prefix_reconciliation() {
        let observed_5 = consecutive(9, 10);
        assert(observed_5); // checks consecutive_rule as consecutive-sequence with segment_gap_and_prefix_reconciliation in retained_decisions::retained_seal_binds_quantity_identity_and_predecessor
        let observed_6 = consecutive(9, 11);
        assert(!observed_6);
        let observed_7 = consecutive(i64::MAX, i64::MIN);
        assert(!observed_7);
        let observed_8 = exact_total(35, 19, 54);
        assert(observed_8); // checks exact_total_rule as prefix-total with segment_gap_and_prefix_reconciliation in retained_decisions::retained_seal_binds_quantity_identity_and_predecessor
        let observed_9 = exact_total(35, 19, 55);
        assert(!observed_9);
        let observed_10 = range_count(20, 29, 10);
        assert(observed_10); // checks range_count_rule as segment-count with segment_gap_and_prefix_reconciliation in segment_head_accepts_only_the_predecessor_shape_for_its_ordinal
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
        assert(!linked); // checks segment_link_rule as segment-gap-refusal with next_segment_must_bind_identity_and_predecessor in retained_decisions::retained_seal_binds_quantity_identity_and_predecessor
    }

    pub fn exact_title_retry() {
        let observed_13 = title_eligible(false, None, 1);
        assert(observed_13); // checks title_eligibility_rule as title-eligibility with exact_title_retry in title_metadata_and_segment_discriminators_preserve_bson_types
        let observed_14 = title_eligible(false, Some(99), 98);
        assert(!observed_14);
        let observed_15 = title_eligible(false, Some(99), 99);
        assert(observed_15);
        let observed_16 = title_eligible(true, Some(0), 100);
        assert(!observed_16);
        let at_limit = title_attempts(3, 3);
        assert(at_limit == Some(3u32)); // checks title_count_rule as title-attempt-limit with exact_title_retry in title_metadata_and_segment_discriminators_preserve_bson_types
        let above_limit = title_attempts(4, 3);
        assert(above_limit == None);
        let negative = title_attempts(-1, 3);
        assert(negative == None);
    }

    pub fn retained_leaf_offsets_and_version_tags() {
        let last = leaf_window(1, 64);
        assert(last == Some((32usize, 64usize))); // checks leaf_window_rule as retained-leaf-range with retained_leaf_offsets_and_version_tags in retained_decisions::sealed_agent_leaf_compares_the_addressed_thirty_two_bytes
        let absent = leaf_window(1, 63);
        assert(absent == None);
        let negative = leaf_window(-1, usize::MAX);
        assert(negative == None);
        let v2 = known_agent_version(Some(2));
        assert(v2); // checks agent_version_rule as agent-version with retained_leaf_offsets_and_version_tags in title_metadata_and_segment_discriminators_preserve_bson_types
        let future = known_agent_version(Some(3));
        assert(!future);
    }

    pub fn attempt_saturation() {
        let next = increment_attempt(4);
        assert(next == 5); // checks increment_attempt_rule as attempt-saturation with attempt_saturation in admission_backoff_caps_without_wrapping_the_attempt
        let capped = increment_attempt(u32::MAX);
        assert(capped == u32::MAX);
    }

    proof fn zero_seed_has_zero_jitter(millis: u64, base: u64)
        requires base <= millis, millis - base < 32,
            forall |i: u64| i < 5 ==> #[trigger] bit_at((millis - base) as u64, i) == 0,
        ensures millis == base,
    {
        let jitter = (millis - base) as u64;
        assert(jitter < 32);
        assert forall |i: u64| i < 5 implies #[trigger] bit_at(jitter, i) == 0 by {};
        assert(jitter == 0) by(bit_vector)
            requires jitter < 32, bit_at(jitter, 0) == 0, bit_at(jitter, 1) == 0,
                bit_at(jitter, 2) == 0, bit_at(jitter, 3) == 0, bit_at(jitter, 4) == 0;
    }

    pub fn retry_caps_even_with_jitter(attempt: u32, seed: u64)
        requires attempt > 0
    {
        let millis = admission_delay(attempt, seed);
        assert(5 <= millis && millis <= 111);
        let first = admission_delay(1, 0);
        let capped = admission_delay(7, 0);
        proof {
            reveal_with_fuel(vstd::arithmetic::power::pow, 5);
            if 5 <= first && first - 5 < 32 {
                assert forall |i: u64| i < 5 implies #[trigger] bit_at((first - 5) as u64, i) == 0 by {
                    assert(bit_at(0, rotated_source(1, i)) == 0) by(bit_vector);
                }
                zero_seed_has_zero_jitter(first, 5);
            }
            if 80 <= capped && capped - 80 < 32
                && (forall |i: u64| i < 5 ==> #[trigger] bit_at((capped - 80) as u64, i)
                    == bit_at(0, rotated_source(7, i))) {
                assert forall |i: u64| i < 5 implies #[trigger] bit_at((capped - 80) as u64, i) == 0 by {
                    assert(bit_at(0, rotated_source(7, i)) == 0) by(bit_vector);
                }
                zero_seed_has_zero_jitter(capped, 80);
            }
        }
        assert(first == 5);
        assert(capped == 80); // checks admission_delay_rule as retry-cap with retry_caps_even_with_jitter in admission_backoff_caps_without_wrapping_the_attempt
    }

    pub fn rotated_jitter_wraps_at_the_word_width(attempt: u32, seed: u64) {
        let bounded = rotated_low_bits(attempt, seed);
        assert(bounded < 32);
        let high_bit = rotated_low_bits(1, 0x8000_0000_0000_0000u64);
        proof {
            assert(rotated_source(1, 0) == 63);
            assert(bit_at(0x8000_0000_0000_0000u64, 63) == 1) by(bit_vector);
            assert(bit_at(high_bit, 0) == 1); // checks five_rotated_bits as retry-jitter-source with rotated_jitter_wraps_at_the_word_width in admission_backoff_caps_without_wrapping_the_attempt
        }
    }

    pub fn lowercase_digest_has_exactly_sixty_four_bytes() {
        let lower = [b'a'; 64];
        let upper = [b'A'; 64];
        let short = [b'a'; 63];
        proof {
            assert forall |i: int| 0 <= i < 64 implies #[trigger] lower@[i] == 97 by {};
            assert(upper@[0] == 65);
        }
        let accepted = lower_hex_64(&lower);
        let wrong_case = lower_hex_64(&upper);
        let wrong_width = lower_hex_64(&short);
        assert(accepted && !wrong_case); // checks lower_hex_rule as hex-case with lowercase_digest_has_exactly_sixty_four_bytes in retained_decisions::retained_marker_epoch_and_lowercase_bytes_have_exact_boundaries
        assert(!wrong_width);
    }

    pub fn execution_refuses_even_with_an_admitted_command() {
        let executing = cleanup_gate(true, true, true);
        assert(executing == CleanupGate::Refused); // checks cleanup_gate_rule as cleanup-execution-first with execution_refuses_even_with_an_admitted_command in retained_decisions::cleanup_admits_retained_work_and_refuses_new_input
        let legacy = cleanup_gate(false, true, false);
        assert(legacy == CleanupGate::CheckLegacyMutation);
        let admitted = cleanup_gate(false, true, true);
        assert(admitted == CleanupGate::Proceed);

        let refused = cleanup_check_required(true, false, true);
        assert(refused == Err(())); // checks cleanup_check_rule as cleanup-check-required with execution_refuses_even_with_an_admitted_command in retained_decisions::cleanup_admits_retained_work_and_refuses_new_input
        let closed = cleanup_check_required(false, true, false);
        assert(closed == Ok(true));
        let open = cleanup_check_required(false, false, false);
        assert(open == Ok(false));
    }

    pub fn retained_input_identity_uses_the_existing_queue() {
        let unchanged = is_new_operation(Some(7), 7);
        let initiated = is_new_operation(None, 7);
        let replaced = is_new_operation(Some(6), 7);
        assert(!unchanged && initiated && replaced); // checks new_operation_rule as cleanup-new-operation with retained_input_identity_uses_the_existing_queue in retained_decisions::cleanup_admits_retained_work_and_refuses_new_input
        let retained = contains_sequence(&[3, 7], 7);
        let missing = contains_sequence(&[3, 7], 8);
        assert(retained && !missing); // checks queue_membership_rule as cleanup-sequence-membership with retained_input_identity_uses_the_existing_queue in retained_decisions::cleanup_admits_retained_work_and_refuses_new_input
        let reordered = retains_queued_inputs(&[3, 7], &[7, 3]);
        let introduced = retains_queued_inputs(&[3, 7], &[3, 8]);
        assert(reordered && !introduced); // checks queued_input_already_admitted as cleanup-queue-membership with retained_input_identity_uses_the_existing_queue in retained_decisions::cleanup_admits_retained_work_and_refuses_new_input
    }

    pub fn check_cleanup_obligation_added() {
        proof { reveal_strlit("operation"); reveal_strlit("other"); reveal_strlit("digest"); reveal_strlit("changed"); }
        let retained = (0u8, "operation", "digest");
        let wrong_effect = (1u8, "operation", "digest");
        let wrong_operation = (0u8, "other", "digest");
        let wrong_digest = (0u8, "operation", "changed");
        let no_work = adds_cleanup_obligation(&[], &[]);
        let initial = adds_cleanup_obligation(&[], &[retained]);
        let same = adds_cleanup_obligation(&[wrong_effect, retained], &[retained, retained]);
        let effect = adds_cleanup_obligation(&[retained], &[retained, wrong_effect]);
        let operation = adds_cleanup_obligation(&[retained], &[retained, wrong_operation]);
        let digest = adds_cleanup_obligation(&[retained], &[wrong_digest, retained]);
        assert(!no_work && initial && !same && effect && operation && digest); // checks cleanup_obligation_added with check_cleanup_obligation_added in retained_decisions::cleanup_obligation_requires_an_exact_previous_match
    }

    pub fn check_empty_effect_journal_evidence() {
        let absent = effect_journal_is_empty(&[], &[]);
        let one = effect_journal_is_empty(&[false], &[Some(0)]);
        let all = effect_journal_is_empty(&[false, false, false], &[Some(0), Some(0)]);
        let last_marker = effect_journal_is_empty(&[false, false, true], &[Some(0), Some(0)]);
        let first_marker = effect_journal_is_empty(&[true, false], &[]);
        let last_array = effect_journal_is_empty(&[false], &[Some(0), Some(1)]);
        let first_array = effect_journal_is_empty(&[false], &[None, Some(0)]);
        assert(absent && one && all && !last_marker && !first_marker && !last_array && !first_array); // checks empty_effect_journal_evidence with check_empty_effect_journal_evidence in retained_decisions::empty_effect_journal_needs_every_absence_and_empty_array
    }

    pub fn closed_legacy_admission_retains_only_existing_work() {
        let input = NewOperation { sends_message: true, turn_sequence: 7 };
        let control = NewOperation { sends_message: false, turn_sequence: 7 };
        let new_input = cleanup_allows_legacy(Some(input), Some(7), true, false, false, false);
        assert(!new_input); // checks legacy_cleanup_compatible as cleanup-reject-new-input with closed_legacy_admission_retains_only_existing_work in retained_decisions::cleanup_admits_retained_work_and_refuses_new_input
        let active = cleanup_allows_legacy(Some(control), Some(7), true, false, false, true);
        let stale = cleanup_allows_legacy(Some(control), Some(6), true, false, false, true);
        assert(active && !stale);

        let existing = LegacyCleanupMutation {
            prior_operation: Some(2),
            next_operation: Some(ObservedOperation { sequence: 2, operation: input }),
            active_turn: Some(7),
            previous_queue: &[3, 7],
            next_queue: &[7],
            prior_first_message: false,
            next_first_message: false,
            logs: &[],
        };
        let accepted = legacy_cleanup_result(existing);
        assert(accepted == Ok(()));
        let first = legacy_cleanup_result(LegacyCleanupMutation { next_first_message: true, ..existing });
        assert(first == Err(())); // checks legacy_cleanup_result_rule as cleanup-legacy-result with closed_legacy_admission_retains_only_existing_work in retained_decisions::cleanup_admits_retained_work_and_refuses_new_input
        let new_control = Some(ObservedOperation { sequence: 3, operation: control });
        let same_turn = legacy_cleanup_result(LegacyCleanupMutation {
            next_operation: new_control, logs: &[CleanupLog::Other, CleanupLog::OwnerMessage], ..existing
        });
        let foreign_turn = legacy_cleanup_result(LegacyCleanupMutation {
            next_operation: new_control, active_turn: Some(6), logs: &[CleanupLog::OwnerMessage, CleanupLog::Other], ..existing
        });
        assert(same_turn == Ok(()) && foreign_turn == Err(()));
        use CleanupLog::TurnStarted;
        let logs: &[CleanupLog] = &[CleanupLog::OwnerMessage, CleanupLog::Other, TurnStarted];
        let mutation = LegacyCleanupMutation { next_operation: new_control, logs, ..existing };
        let turns = legacy_cleanup_result(mutation);
        assert(legacy_cleanup_result_rule(mutation, turns));
        assert(exists |i: int| 0 <= i < mutation.logs@.len()
            && #[trigger] mutation.logs@[i] is TurnStarted) by {
            assert(0 <= 2int < mutation.logs@.len());
            assert(mutation.logs@[2] is TurnStarted);
        }
        assert(turns == Err(())) by {
            reveal(legacy_cleanup_result_rule);
        }
    }

    pub fn cleanup_visits_each_retained_log() {
        use CleanupLog::*;
        let empty = classify_cleanup_logs(&[]);
        assert(empty == (false, false));
        let other = classify_cleanup_logs(&[Other]);
        assert(other == (false, false));
        let turn = classify_cleanup_logs(&[TurnStarted]);
        assert(turn == (true, false));
        let mixed = classify_cleanup_logs(&[TurnStarted, Other, OwnerMessage]);
        assert(mixed == (true, true)); // checks cleanup_log_presence with cleanup_visits_each_retained_log in retained_decisions::cleanup_admits_retained_work_and_refuses_new_input
        let reverse = classify_cleanup_logs(&[OwnerMessage, Other, TurnStarted]);
        assert(reverse == (true, true));
    }

    pub fn a_single_channel_marker_protects_retained_storage() {
        let retained = retains_channel_storage(&[false, true, false]);
        let ordinary = retains_channel_storage(&[false, false, false]);
        assert(retained && !ordinary); // checks marker_presence_rule as retention-marker-present with a_single_channel_marker_protects_retained_storage in retained_decisions::retained_marker_epoch_and_lowercase_bytes_have_exact_boundaries
    }

    pub fn finalization_refuses_an_orphaned_history_seal() {
        let orphan = finalization_presence(false, true);
        assert(orphan == Err(())); // checks finalization_presence_rule as finalization-presence with finalization_refuses_an_orphaned_history_seal in retained_decisions::corrupt_or_unsealed_retirement_never_becomes_an_ordinary_sandbox
        let ordinary = finalization_presence(false, false);
        assert(ordinary == Ok(false));
        let receipt = finalization_presence(true, true);
        assert(receipt == Ok(true));
    }

    pub fn finalization_requires_the_exact_sealed_identity() {
        let identity = FinalizationIdentity { allocation: "allocation", sandbox: "sandbox", created_at: "then" };
        let matching = finalization_identity(1, identity, identity);
        assert(matching == Ok(())); // checks finalization_identity_rule as finalization-identity with finalization_requires_the_exact_sealed_identity in retained_decisions::historical_receipt_round_trip_retains_canonical_digests
        proof {
            reveal_strlit("sandbox");
            reveal_strlit("other");
        }
        let foreign = finalization_identity(1, identity, FinalizationIdentity { sandbox: "other", ..identity });
        assert(foreign == Err(()));
        let old_schema = finalization_identity(0, identity, identity);
        assert(old_schema == Err(()));
        proof {
            reveal_strlit("recorded");
            reveal_strlit("different");
        }
        let digest = retained_text(Some("recorded"), "recorded");
        let missing = retained_text(None, "recorded");
        let stale = retained_text(Some("recorded"), "different");
        assert(digest == Ok(()) && missing == Err(()) && stale == Err(())); // checks retained_text_rule as finalization-text with finalization_requires_the_exact_sealed_identity in retained_decisions::corrupt_or_unsealed_retirement_never_becomes_an_ordinary_sandbox
    }

    pub fn finalization_requires_retirement_without_live_work() {
        let hex = [b'0'; 64];
        let facts = RetiredFinalization {
            status: Some("retired"), retired_at: Some("then"), sealed_at: "then", receipt_at: "then",
            purge_pending: false, has_runtime: false, has_home: false, work_step: Some("none"),
            has_work_lease: false, has_credential: false, has_pending_credential: false,
            has_revoke_debt: false, provider_finality: &hex, retirement_state: &hex, storage_audit: &hex,
        };
        let retired = finalization_retired(facts);
        assert(retired == Ok(()));
        proof {
            reveal_strlit("active");
            reveal_strlit("retired");
        }
        let not_retired = finalization_retired(RetiredFinalization { status: Some("active"), ..facts });
        assert(not_retired == Err(())); // checks finalization_retired_rule as finalization-retired with finalization_requires_retirement_without_live_work in retained_decisions::corrupt_or_unsealed_retirement_never_becomes_an_ordinary_sandbox
        let live = finalization_retired(RetiredFinalization { has_work_lease: true, ..facts });
        assert(live == Err(()));
    }

    pub fn check_manual_startup_journals(
        evidence: &ManualStartupEvidence<'_>,
        stored: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
        expected: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
    ) {
        let allowed = manual_startup_delete_allowed(evidence, stored, expected);
        let ghost startup = evidence.startup_markers@;
        let ghost journal = evidence.retained_markers@;
        let ghost arrays = evidence.work_arrays@;
        let ghost dirty = (exists |i: int| 0 <= i < startup.len() && #[trigger] startup[i])
            || (exists |i: int| 0 <= i < journal.len() && #[trigger] journal[i])
            || (exists |i: int| 0 <= i < arrays.len() && #[trigger] arrays[i] != Some(0usize));
        assert(allowed ==> !dirty); // checks manual_startup_delete_rule with check_manual_startup_journals in retained_decisions::manual_startup_delete_requires_both_clear_journals
        assert(allowed ==> stored is Some && expected is Some);
    }

    pub fn check_archive_root_list() {
        let absent = register_archive_roots(&[]);
        let one = register_archive_roots(&[("home", true, 1)]);
        let pinned = register_archive_roots(&[("home", true, 1), ("state", true, 2), ("transfer", true, 3)]);
        let duplicate_tail = register_archive_roots(&[
            ("home", true, 1), ("state", true, 2), ("transfer", true, 3), ("home", true, 4),
        ]);
        let invalid_first = register_archive_roots(&[
            ("home", false, 1), ("state", true, 2), ("transfer", true, 3),
        ]);
        proof {
            reveal_with_fuel(archive_role_prefix, 6);
            reveal_strlit("home");
            reveal_strlit("state");
            reveal_strlit("transfer");
            reveal_strlit("attachments");
        }
        let ghost valid_prefixes = absent == Some(EMPTY_ARCHIVE_ROOTS) && one is Some && one->Some_0.home
            && pinned is Some && pinned->Some_0.home && pinned->Some_0.state && pinned->Some_0.transfer;
        assert(valid_prefixes && duplicate_tail is None && invalid_first is None); // checks archive_role_list_rule with check_archive_root_list in archive_request_requires_unique_pinned_primary_roots
    }

    pub fn archive_request_rejects_identity_controls_and_root_overflow() {
        let full_identity: &[u8] = &[b'x'; 512];
        let c1_control: &[u8] = &[b'x', 194, 159];
        proof {
            assert forall |i: int| 0 <= i < 512
                implies !#[trigger] archive_control_at(full_identity@, i) by {
                assert(full_identity@[i] == b'x');
            }
            assert(archive_control_at(c1_control@, 1));
        }
        let longest_identity = archive_identity(full_identity);
        let control_identity = archive_identity(c1_control);
        assert(longest_identity && !control_identity); // checks archive_identity_rule as archive-identity with archive_request_rejects_identity_controls_and_root_overflow in archive_request_binds_its_operation_and_exclusion_authority
        let unrelated_multibyte = archive_identity(&[195, 159]);
        assert(unrelated_multibyte);
        let digest = [b'a'; 64];
        let facts = ArchiveRequestFacts {
            format: 1, nil_operation: false, operation: "op", canonical_operation: "op", expected_revision: 1,
            epoch: 1, sandbox: &[b's'], home: &[b'h'], source: &digest, intent: &digest,
            cohort: &digest, exclusion: &digest, roots: 3, absolute_exclusion: true,
        };
        let exact = archive_request(facts);
        assert(exact == Ok(()));
        proof {
            reveal_strlit("op");
            reveal_strlit("alias");
        }
        let aliased_op = archive_request(ArchiveRequestFacts { operation: "alias", ..facts });
        assert(aliased_op == Err(()));
        let too_many_roots = archive_request(ArchiveRequestFacts { roots: 17, ..facts });
        assert(too_many_roots == Err(())); // checks archive_request_rule as archive-request with archive_request_rejects_identity_controls_and_root_overflow in archive_request_binds_its_operation_and_exclusion_authority
        let roles = ArchiveRoots { home: true, state: true, transfer: true, attachments: false };
        let pinned = archive_request_roots(roles, &[]);
        assert(pinned == Ok(()));
        let one = archive_request_roots(roles, &[false]);
        assert(one == Ok(()));
        let several = archive_request_roots(roles, &[false, false, false]);
        assert(several == Ok(()));
        let last = archive_request_roots(roles, &[false, false, true]);
        let first = archive_request_roots(roles, &[true, false, false]);
        assert(last == Err(()) && first == Err(())); // checks archive_request_roots_rule as archive-request-roots with archive_request_rejects_identity_controls_and_root_overflow in archive_request_requires_unique_pinned_primary_roots
    }

    pub fn retained_page_and_binding_keep_their_exact_refusals() {
        let first_page = transaction_page_limit(1);
        let zero_page = transaction_page_limit(0);
        assert(first_page == Ok(()) && zero_page == Err(())); // checks transaction_page_limit_rule as transaction-page-limit with retained_page_and_binding_keep_their_exact_refusals in transaction_page_reports_exact_limits_and_driver_errors
        let outside = transaction_page_limit(257);
        assert(outside == Err(()));
        let binding_ok = binding_version_result(Some(42));
        assert(binding_ok == Ok(42));
        let binding_overflow = binding_version_result(None);
        let ghost binding_error = match binding_overflow {
            Err(reason) => reason@ == "binding version exceeds the BSON integer range"@,
            _ => false,
        };
        assert(binding_error); // checks binding_version_rule as binding-version with retained_page_and_binding_keep_their_exact_refusals in retained_decisions::binding_bson_versions_refuse_unsigned_values_above_the_signed_range
    }

    pub fn log_envelopes_distinguish_absence_from_segmented_fields() {
        let old = envelope_mode(Some(1), false);
        assert(old == Ok(EnvelopeMode::Legacy));
        let mixed = envelope_mode(Some(1), true);
        assert(mixed == Err(EnvelopeRefusal::MixedLegacy)); // checks envelope_mode_rule as envelope-mode with log_envelopes_distinguish_absence_from_segmented_fields in title_metadata_and_segment_discriminators_preserve_bson_types
        let unknown = envelope_mode(Some(3), false);
        assert(unknown == Err(EnvelopeRefusal::Unsupported));
        let modern = envelope_mode(Some(2), true);
        assert(modern == Ok(EnvelopeMode::Segmented));
        let hex = [b'0'; 64];
        let modern_fields = segmented_fields(Some("segmented_v1"), &hex, 1);
        assert(modern_fields == Ok(()));
        let no_revision = segmented_fields(Some("segmented_v1"), &hex, 0);
        assert(no_revision == Err(())); // checks segmented_fields_rule as envelope-fields with log_envelopes_distinguish_absence_from_segmented_fields in title_metadata_and_segment_discriminators_preserve_bson_types
    }

    pub fn log_leaf_compares_the_addressed_bytes() {
        let leaves: &[u8] = &[0x42u8; 64];
        let expected: &[u8] = &[0x42u8; 32];
        let other: &[u8] = &[0x43u8; 32];
        proof {
            assert(other@[0] == 0x43);
            assert(leaves@[32] == 0x42);
        }
        let matching = check_leaf_bytes(leaves, 1, expected);
        assert(matching == Ok(()));
        let different = check_leaf_bytes(leaves, 1, other);
        assert(different == Err(())); // checks leaf_bytes_rule as leaf-bytes with log_leaf_compares_the_addressed_bytes in retained_decisions::sealed_agent_leaf_compares_the_addressed_thirty_two_bytes
        let missing = check_leaf_bytes(leaves, 2, expected);
        assert(missing == Err(()));
    }

    pub fn segment_heads_and_seals_reconcile_their_stored_quantities() {
        let incarnation = [b'a'; 64];
        let segment = SegmentRecord {
            format: 1, agent_bytes: 3, incarnation: &incarnation, ordinal: 0, first: 1,
            last: 1, entries: 1, bytes: 12, total_entries: 1, total_bytes: 12, predecessor: None,
        };
        let first_segment = segment_record(segment, 1024);
        assert(first_segment == Ok(()));
        let foreign_predecessor = segment_record(SegmentRecord { predecessor: Some(true), ..segment }, 1024);
        assert(foreign_predecessor == Err(())); // checks segment_record_rule as segment-record with segment_heads_and_seals_reconcile_their_stored_quantities in segment_head_accepts_only_the_predecessor_shape_for_its_ordinal
        let head = HeadRecord {
            segment, revision: 1, projection_format: 1, evidence_generation_bytes: 8,
            projection_through: 1, migration: "2026-11-05-am-log-segment-readers-v1",
            reader: "agent_log_segments_v1",
        };
        let active_head = head_record(head, 1024);
        assert(active_head == Ok(()));
        let empty_bytes = head_record(HeadRecord {
            segment: SegmentRecord { bytes: 0, total_bytes: 0, ..segment }, ..head
        }, 1024);
        assert(empty_bytes == Err(())); // checks head_record_rule as head-record with segment_heads_and_seals_reconcile_their_stored_quantities in segment_head_accepts_only_the_predecessor_shape_for_its_ordinal
        let seal = SealRecord {
            segment, generic_leaves: true, leaf_bytes: 32, digest_version: "sha256_raw_bson_v1",
            storage_kind: "mongo", source_format: "legacy_v1", operation_bytes: 3,
        };
        let sealed = seal_record(seal, 1024);
        assert(sealed == Ok(()));
        let extra_leaf = seal_record(SealRecord { leaf_bytes: 64, ..seal }, 1024);
        assert(extra_leaf == Err(())); // checks seal_record_rule as seal-record with segment_heads_and_seals_reconcile_their_stored_quantities in retained_decisions::retained_seal_binds_quantity_identity_and_predecessor
        let parts = seal_identity_parts("agent", "incarnation", -7);
        assert((parts.0@, parts.1@, parts.2) == ("agent"@, "incarnation"@, -7i64)); // checks seal_identity_parts_rule as seal-identity-parts with segment_heads_and_seals_reconcile_their_stored_quantities in retained_decisions::segment_envelope_and_seal_identity_bind_the_original_agent
    }

    pub fn uncertain_commit_binds_its_readback() {
        let plan = commit_plan(CommitObservation::Ambiguous(Some(71u64)));
        assert(plan == CommitPlan::ReadSnapshotAt(71u64)); // checks commit_plan_rule as commit-readback-time with uncertain_commit_binds_its_readback in archive_hold_and_commit_observations_refuse_unproved_release
        let missing = commit_plan::<u64>(CommitObservation::Ambiguous(None));
        assert(missing == CommitPlan::Unknown);
        let expected = CommitReceipt { manifest: "manifest", custody: "custody", verification: "one" };
        let stale = CommitReceipt { manifest: "manifest", custody: "custody", verification: "two" };
        let missing = confirms_archive_commit(Some(expected), None);
        assert(!missing);
        let changed = confirms_archive_commit(Some(expected), Some(stale));
        assert(!changed); // checks commit_evidence_rule as archive-commit-verification-binding with uncertain_commit_binds_its_readback in archive_hold_and_commit_observations_refuse_unproved_release
        let identical = confirms_archive_commit(Some(expected), Some(expected));
        assert(identical);
        let not_required = confirms_archive_commit(None, None);
        assert(not_required);
    }

    pub fn terminal_epoch_and_release_window_boundaries() {
        let stale = failed_epoch_is_current(Some(8), 7);
        let active = failed_epoch_is_current(Some(8), 8);
        assert(!stale && active); // checks failed_epoch_rule as failed-epoch-identity with terminal_epoch_and_release_window_boundaries in retained_decisions::retained_marker_epoch_and_lowercase_bytes_have_exact_boundaries
        let boundary = exclusion_window(100, 86_500, 100);
        let expired = exclusion_window(100, 200, 200);
        let too_long = exclusion_window(100, 86_501, 101);
        assert(boundary && !expired && !too_long); // checks exclusion_window_rule as release-window-expiry with terminal_epoch_and_release_window_boundaries in exclusion_receipt_requires_the_original_roots_and_all_authority_fields
    }

    pub fn no_unconfirmed_archive_release() {
        let first_marker = archive_without_gate(&[true, false, false]);
        let last_marker = archive_without_gate(&[false, false, true]);
        assert(first_marker == None && last_marker == None); // checks archive_without_gate_rule as archive-marker-needs-reconciliation with no_unconfirmed_archive_release in archive_hold_and_commit_observations_refuse_unproved_release
        let single = archive_without_gate(&[true]);
        assert(single == None);
        let empty = archive_without_gate(&[]);
        assert(empty == Some(false));
        let ordinary = archive_without_gate(&[false, false, false]);
        assert(ordinary == Some(false));
        let observed_19 = complete_census(3, 2, 2, true);
        assert(!observed_19); // checks complete_census_rule as archive-census-duplicate with no_unconfirmed_archive_release in archive_hold_and_commit_observations_refuse_unproved_release
        let observed_20 = complete_census(2, 2, 2, false);
        assert(!observed_20);
        let observed_21 = complete_census(2, 2, 2, true);
        assert(observed_21);
        let refused = finish_archive(Ok(()), || -> (reply: Result<(), u8>)
            ensures reply == Err(9u8),
        { Err(9u8) });
        assert(refused == Err(9u8)); // checks archive_release_rule as archive-release-confirmation with no_unconfirmed_archive_release in archive_release_requires_source_and_the_exact_verification_receipt
    }

    pub fn receipt_does_not_verify_another_custody_record() {
        let expected = ReceiptFields { manifest: "manifest-a", custody: "custody-a" };
        let observed = ReceiptFields { manifest: "manifest-a", custody: "custody-b" };
        let accepted = archive_receipt_matches(expected, observed, || -> (matches: bool)
            requires false,
            ensures matches,
        { true });
        assert(!accepted); // checks archive_receipt_rule as archive-receipt-custody-binding with receipt_does_not_verify_another_custody_record in archive_release_requires_source_and_the_exact_verification_receipt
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
        assert(retained && !foreign); // checks census_membership_rule as historical-exact-namespace with historical_census_omits_only_canonical_empty_rows in historical_inventory_requires_empty_rows_for_later_collections

        let contains_documents = historical_namespace_compatible(false, 1, 0, true,
            || -> (canonical: bool) requires false, ensures canonical, { true });
        assert(!contains_documents);
        let contains_objects = historical_namespace_compatible(false, 0, 0, false,
            || -> (canonical: bool) ensures canonical, { true });
        assert(!contains_objects); // checks historical_namespace_rule as historical-nonempty-objects with historical_census_omits_only_canonical_empty_rows in historical_inventory_requires_empty_rows_for_later_collections
        let empty = historical_namespace_compatible(false, 0, 0, true,
            || -> (canonical: bool) ensures canonical, { true });
        assert(empty);
    }
}

mod agent_access_collections_client;
mod agent_access_owner_authority_client;
mod agent_access_phase_encoding_client;
mod agent_access_record_checks_client;
mod agent_access_worker_client;

mod pause_publication_client;
mod pause_suspend_source_client;
mod pause_store_intake_client;

mod retained_provider_readback_client;
mod retained_revive_readback_client;
mod retained_settlement_client;
mod retained_transition_permit_client;
mod title_evidence_client;

mod legacy_integrity_rules_client;
mod legacy_proof_client;

mod retention_plan_client;

mod publication_read_plan_client;

mod agent_log_write_plan_client;

mod inactivity_read_plan_client;

mod publication_admission_rules_client;

mod rollout_slot_plan_client;

mod staged_evidence_plan_client;

mod scoped_evidence_client;
mod scoped_workspace_page_client;

mod workspace_lease_choice_client;
mod workspace_control_client;
mod control_attempt_client;
mod control_lineage_client;
mod control_lineage_fence_client;
mod agent_admission_client;
mod admission_records_client;
mod admission_commit_client;
mod admission_errors_client;
mod cancel_output_revisions_client;
mod control_retry_client;
mod control_transaction_client;
mod control_publication_client;
mod runtime_attachment_client;
mod restart_dispatch_client;
mod restart_predecessor_client;
mod restart_work_client;
mod stop_evidence_client;

mod rollout_gate_client;

mod writer_batch_client;
mod writer_capacity_client;
mod writer_encoding_client;
mod writer_head_client;
mod writer_preflight_client;
mod writer_rollover_client;
mod writer_seal_client;

mod control_publication_error_client;
mod stop_settlement_client;

mod writer_link_client;
mod writer_projection_custody_client;

mod legacy_log_budget_client;
mod inactivity_certification_client;
mod inactivity_activity_client;
mod inactivity_precheck_client;
mod maintenance_reconciliation_client;
mod recovery_accepted_authority_client;
mod recovery_authority_client;
mod recovery_preparation_client;
mod recovery_restart_client;
mod recovery_settlement_client;
mod recovery_source_client;
mod recovery_transactions_client;
mod reopen_history_client;
mod reopen_receipt_client;
mod retirement_child_fence_client;
mod retirement_receipt_client;
mod record_rules_client;
mod id_list_client;

mod command_review_projection_client;

mod delete_publication_client;

mod account_fence_client;

mod writer_reconcile_client;

mod writer_projection_limits_client;

mod writer_evidence_header_client;

mod writer_evidence_record_client;

mod settlement_readback_client;

mod restart_ready_custody_client;

mod agent_snapshot_client;
mod source_keys_client;
mod writer_evidence_key_client;
mod agent_purged_message_client;
mod agent_startup_attempt_client;
mod agent_startup_claim_client;
mod agent_startup_failure_class_client;
mod agent_startup_lineage_client;
mod agent_startup_notice_client;
mod agent_startup_parent_client;
mod agent_startup_projection_client;
mod agent_startup_refusal_client;
mod agent_startup_scope_client;
mod agent_startup_reservation_client;
mod agent_startup_sign_in_client;

mod startup_open_rules_client;

mod writer_projection_rows_client;

mod numbered_phase_client;

mod operation_readback_client;

mod channel_reuse_client;

mod reconciliation_park_write_client;

mod channel_storage_retention_client;

mod create_allocation_dispatch_client;
mod cold_receiver_client;
mod home_dispatch_client;
mod rollback_home_client;

mod active_certificate_successor_client;

mod archive_collection_census_client;

mod archive_receipt_selection_client;

mod command_row_rules_client;

mod retirement_activity_client;

mod retirement_budget_client;

mod agent_log_codec_client;

mod retirement_root_digest_client;

mod active_certificate_frame_client;
mod active_certificate_readback_client;

mod lane_settlement_client;

mod lane_counters_client;

mod claim_query_client;

mod active_certificate_prepare_client;

mod admission_retry_client;

mod isolated_pool_client;

mod turn_timeout_discovery_client;

mod turn_timeout_purge_client;

mod operation_claims_client;

mod turn_timeout_publication_client;

mod restart_acceptance_receipt_client;

mod result_rules_client;

mod current_result_client;

mod receipt_binding_client;

mod capacity_source_receipt_client;

mod receipt_read_client;
mod recovery_worker_client;

mod carrier_replace_client;

mod carrier_envelope_client;

mod recovery_original_open_client;

mod carrier_scalars_client;

mod carrier_fields_client;

mod carrier_discriminators_client;

mod carrier_nullable_client;

mod carrier_key_client;

mod settlement_quota_client;

mod settlement_claim_client;

mod accepted_owner_client;

mod capacity_parent_fence_client;

mod capacity_policy_fence_client;

mod capacity_lineage_bounds_client;

mod capacity_admission_source_client;

mod capacity_restart_route_client;

mod capacity_checkpoint_source_client;

mod capacity_agent_fence_client;

mod receiver_incarnation_readback_client;

mod receiver_incarnation_client;

mod agent_log_audit_command_client;

mod task_audit_client;

mod capacity_commit_result_client;

mod capacity_status_projection_client;

mod desktop_lease_evidence_client;

mod capacity_lineage_cursor_client;

mod agent_tool_open_fence_client;

mod create_terminal_custody_client;

mod checkpoint_part_layout_client;

mod agent_tool_open_identity_client;

mod writer_admission_client;

mod suggestions_client;

mod open_reply_loss_client;

mod legacy_history_client;

mod work_lease_renewal_client;

mod workspace_removal_child_finality_client;
mod workspace_admission_retry_client;
mod sealed_retirement_discovery_client;
mod snapshot_agent_projection_client;
mod work_lease_parent_client;
mod work_lease_update_client;
mod sandbox_summary_projection_client;
mod snapshot_batched_children_client;
mod snapshot_sandbox_read_client;
mod work_claim_authority_client;
mod snapshot_batch_page_client;
mod workspace_orphan_deferral_client;
mod writer_floor_client;
mod active_receiver_renewal_client;
mod workspace_numbered_renewal_client;
mod workspace_publication_save_client;
mod workspace_removal_admission_client;
mod workspace_effect_target_client;
mod workspace_directory_tombstones_client;
mod workspace_removal_children_client;
mod workspace_removal_cascade_client;
mod work_envelope_client;
mod workspaces_client;
mod stale_turn_evidence_client;
mod stale_turn_settlement_client;
mod child_writer_claims_client;
mod owner_hierarchy_client;
mod work_publication_client;
mod workspace_revival_client;
mod snapshot_hierarchy_client;
mod workspace_prepare_recovery_client;
mod workspace_removal_preparation_client;
mod workspace_due_page_client;
mod workspace_operation_custody_client;
mod workspace_admission_client;
mod active_receiver_client;

mod image_update_ingress_client;

mod image_update_permit_client;
mod sandbox_collections_client;
mod pending_interrupt_pickup_client;
mod launch_repair_receipt_client;
mod message_feedback_client;
mod image_update_admission_client;
mod delete_offline_path_client;
mod delete_checkout_identity_client;
mod checkpoint_tombstone_client;
mod home_backup_codec_client;
mod home_backup_retirement_client;
mod home_backup_retention_client;
mod segment_collection_lookup_client;
mod agent_admission_parent_client;
mod agent_admission_placement_client;
mod agent_admission_replay_source_client;
mod agent_observation_refresh_round_client;
mod agent_observation_lease_client;
mod creation_admission_client;
mod skill_claim_client;
mod recovery_observations_client;
mod recovery_presence_client;
mod recovery_discovery_client;
mod agent_inspection_park_client;
mod inspection_parking_client;
mod publication_apply_client;
mod retry_audit_client;
mod publication_history_client;
mod retry_history_client;
mod title_history_client;
mod retry_audit_telemetry_client;
mod publication_log_client;
mod publication_receipt_client;
mod failure_pacing_client;
mod work_discovery_client;
mod hold_query_client;
mod ownership_hold_client;
mod retained_retry_client;
mod publication_contention_client;
mod delete_retained_startup_client;
mod delete_finality_shape_client;
mod connection_observations_client;
mod lifecycle_claims_client;
mod lifecycle_writes_client;
mod observation_acquisition_client;
mod observation_custody_client;
mod observation_reads_client;
mod agent_displaced_lease_client;
mod agent_due_work_client;
mod owner_stop_client;
mod restart_dispatch_record_client;
mod restart_pin_client;
mod restart_plan_client;
mod restart_admission_client;
mod restart_attempt_client;
mod inherited_answers_client;
mod receiver_pause_client;
mod stop_runtime_client;
mod restart_ready_client;
mod restart_rollback_client;
mod publication_parents_client;
mod publication_step_client;
mod publication_write_client;
mod retired_sandbox_client;
mod startup_claim_client;
mod work_claim_client;
mod startup_custody_client;
mod startup_parents_client;
mod startup_publication_client;
mod startup_readback_client;
mod startup_ready_client;
mod startup_source_client;
mod adoption_witness_client;
mod task_activity_client;
mod task_status_client;
mod skill_result_client;
mod sign_in_client;
mod pending_adoption_client;
mod adoption_retirement_client;
mod adoption_selection_client;
mod adoption_staging_client;
mod inspection_settlement_client;
mod control_receipt_client;
mod retained_revive_agents_client;
mod retirement_prefetch_client;
mod folded_claim_client;

mod transaction_terminal_client;

mod transaction_publication_client;

mod retained_revive_dispatch_client;

mod command_successor_client;
mod lifecycle_readback_client;
mod lost_revive_client;
mod operator_retirement_client;
mod reopen_refusal_client;
mod revive_command_settlement_client;

mod image_update_followup_client;
mod operation_claim_client;
mod operation_completion_client;
mod operation_phase_client;
mod phase_write_client;

mod launch_repair_provider_client;
mod launch_repair_readback_client;
mod image_update_batch_client;
mod image_update_permits_client;
mod image_update_recovery_client;
mod lifecycle_agent_list_client;
mod recovery_pause_client;
mod create_progress_client;
mod cold_allocation_client;
mod image_update_request_client;
mod writer_evidence_acceptance_client;
mod writer_evidence_output_row_client;
mod retirement_parent_custody_client;
mod admission_replay_client;
mod admission_names_client;
mod control_records_client;
mod failed_admission_client;
mod control_authority_client;
mod control_preparation_client;
mod runtime_route_client;
mod agent_operation_client;
mod event_append_client;
mod exclusive_sessions_client;
mod legacy_sessions_client;
mod agent_records_client;
mod sandbox_records_client;
mod unpublished_recovery_admission_client;
mod startup_containment_client;
mod event_reads_client;
mod retirement_credential_marker_client;
mod runtime_selection_client;
mod runtime_cutover_client;

mod transaction_scope_client;
mod writer_bootstrap_client;
mod writer_commit_client;
mod writer_fields_client;
mod writer_output_client;
mod writer_transactions_client;
mod append_readback_client;
mod gate_command_client;
mod keyed_append_client;
mod ordinary_client;
mod scan_telemetry_client;
mod log_terminal_client;
mod log_retirement_client;
mod log_conversation_client;
mod active_certificate_stored_client;
mod agent_log_active_prepare_client;
mod agent_log_answer_client;
mod agent_log_audit_progress_client;
mod agent_log_audit_unit_client;
mod agent_log_batch_client;
mod agent_log_capture_client;
mod agent_log_complete_scan_client;
mod agent_log_recovery_client;
mod agent_log_scan_options_client;
mod agent_log_segment_client;
mod agent_log_semantic_audit_client;
mod agent_log_transcript_client;
mod agent_log_window_client;
mod command_evidence_client;
mod legacy_append_client;
mod legacy_log_audit_client;
mod segment_schema_client;
mod segment_work_client;
mod log_adoption_client;
mod log_checkpoint_client;
mod compared_client;
mod ledger_collection_progress_client;
mod agent_worktree_recovery_client;
mod command_ledger_client;
mod appended_event_client;
mod keyed_attempt_end_client;
mod agent_log_store_client;
mod first_command_client;
mod reuse_publication_client;
mod reuse_history_client;
mod agent_reuse_client;
mod agent_creation_client;
mod agent_roster_client;
mod trigger_first_messages_client;
mod first_message_replay_client;
mod first_message_execution_client;
mod first_message_attachment_client;
mod first_message_projection_client;
mod stop_receipt_client;
mod startup_failure_custody_client;
mod command_custody_client;
mod removed_checkout_client;
mod sandbox_custody_validation_client;
mod current_publication_binding_client;
mod retained_log_validation_client;
mod agent_tool_open_admission_client;
mod checkpoint_publication_replay_client;
mod agent_tool_attachment_admission_client;
mod admission_parent_guard_client;
mod adoption_position_guard_client;
mod adoption_postimage_client;
mod lifecycle_claim_release_client;
mod lifecycle_ingress_scope_client;
mod moved_custody_client;
mod observation_acquisition_postimage_client;
mod observation_extension_client;
mod observation_pairing_client;
mod observation_refresh_guard_client;
mod recovery_publication_matches_client;
mod restart_dispatch_guard_client;
mod restart_live_window_client;
mod restart_pin_guard_client;
mod retry_pending_bytes_client;
mod segment_route_evidence_client;
mod skill_atomic_guards_client;
mod startup_live_row_client;
mod startup_postimage_client;
mod stopped_carry_parent_client;
mod task_history_order_client;
mod task_history_selection_client;
