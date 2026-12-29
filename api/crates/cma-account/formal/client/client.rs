use cma_account::erasure::*;
use cma_account::profile_sources::sources;
use vstd::prelude::*;

verus! {

pub fn protected_ancestry_alone_blocks_erasure() {
    let organization = protects_record(true, false);
    let linked = protects_record(false, true);
    let unrelated = protects_record(false, false);
    assert(organization && linked && !unrelated); // checks protection_rule as protection with protected_ancestry_alone_blocks_erasure in protection_covers_organization_and_linked_records
}

pub fn either_billing_obligation_blocks_erasure() {
    let pending = unsettled_billing(true, 0);
    let retained = unsettled_billing(false, 1);
    let settled = unsettled_billing(false, 0);
    assert(pending && retained && !settled); // checks billing_rule as billing with either_billing_obligation_blocks_erasure in billing_requires_all_obligations_to_settle
}

pub fn a_missing_time_or_early_observation_cannot_end_grace() {
    let deadline = purge_deadline_elapsed(Some(20), Some(20));
    let early = purge_deadline_elapsed(Some(20), Some(19));
    let unidentified = purge_deadline_elapsed(Some(20), None);
    assert(deadline && !early && !unidentified); // checks grace_rule as grace with a_missing_time_or_early_observation_cannot_end_grace in purge_grace_has_an_inclusive_deadline
}

pub fn purge_requires_the_current_retired_revision_without_debt() {
    let ready = purge_snapshot_admitted(3, 3, true, true, true);
    let stale = purge_snapshot_admitted(4, 3, true, true, true);
    let active = purge_snapshot_admitted(3, 3, false, true, true);
    let owed = purge_snapshot_admitted(3, 3, true, false, true);
    let early = purge_snapshot_admitted(3, 3, true, true, false);
    assert(ready && !stale && !active && !owed && !early); // checks purge_snapshot_rule as purge-snapshot with purge_requires_the_current_retired_revision_without_debt in purge_requires_retired_revision_grace_and_settled_revocations
}

pub fn retirement_refuses_any_live_custody() {
    let ready = retirement_custody_ready(true, false, false, false);
    let active = retirement_custody_ready(false, false, false, false);
    let runtime = retirement_custody_ready(true, true, false, false);
    let home = retirement_custody_ready(true, false, true, false);
    let archived = retirement_custody_ready(true, false, false, true);
    assert(ready && !active && !runtime && !home && !archived); // checks retirement_custody_rule as retirement-custody with retirement_refuses_any_live_custody in qualification_refuses_live_or_archived_custody
}

pub fn parent_fence_distinguishes_missing_and_observed_fields(observed: u64) {
    let present = retirement_parent_field(Some(observed));
    let absent = retirement_parent_field(None::<u64>);
    assert(present == ParentFence::Equals(observed) && absent == ParentFence::Absent); // checks parent_fence_rule as parent-field with parent_fence_distinguishes_missing_and_observed_fields in parent_fences_keep_presence_and_exact_value
    let zero = retirement_parent_field(Some(0u64));
    assert(zero == ParentFence::Equals(0u64));
}

pub fn exactly_one_retirement_parent_must_match() {
    let absent = retirement_parent_fenced(0);
    let matched = retirement_parent_fenced(1);
    let ambiguous = retirement_parent_fenced(2);
    assert(!absent && matched && !ambiguous); // checks parent_match_rule as parent-match with exactly_one_retirement_parent_must_match in parent_fences_keep_presence_and_exact_value
}

pub fn the_parent_fence_carries_the_claim_and_credential_fields(claim: &str) {
    let plan = retirement_parent_fields(claim);
    assert(plan@[3] == claim && plan@[4] == "credential_issuance_fence"); // checks parent_fields_rule as parent-fields with the_parent_fence_carries_the_claim_and_credential_fields in parent_fences_keep_presence_and_exact_value
    let literal = retirement_parent_fields("fixture_claim");
    assert(literal@ == seq!["retirement_seal", "retirement_expected_debt_groups", "purge_after", "fixture_claim", "credential_issuance_fence"]);
}

pub fn receipt_redaction_replaces_the_author_and_erases_the_text() {
    let removed = redact_comment_receipt("owner".to_owned(), "text".to_owned(), true, "deleted-account");
    let retained = redact_comment_receipt("other".to_owned(), "unchanged".to_owned(), false, "deleted-account");
    assert(removed.0@ == "deleted-account"@ && removed.1@.len() == 0 && retained.0@ == "other"@ && retained.1@ == "unchanged"@); // checks comment_receipt_rule as comment-receipt with receipt_redaction_replaces_the_author_and_erases_the_text in redaction_leaves_other_authors_and_text_intact
}

pub fn an_observed_deadline_never_fires_before_its_timestamp(due: i64, now: i64) {
    let elapsed = purge_deadline_elapsed(Some(due), Some(now));
    assert(elapsed ==> due <= now);
}

pub fn a_retirement_snapshot_never_authorizes_a_different_revision(revision: u64, expected: u64, retired: bool, revocations_clear: bool, grace_elapsed: bool) {
    let admitted = purge_snapshot_admitted(revision, expected, retired, revocations_clear, grace_elapsed);
    assert(admitted ==> revision == expected && retired && revocations_clear && grace_elapsed);
}


pub fn work_cannot_run_while_leased() {
    let free = work_due(true, true, None);
    let leased = work_due(true, true, Some(false));
    let expired = work_due(true, true, Some(true));
    assert(free && !leased && expired); // checks work_due_rule as work-due with work_cannot_run_while_leased in deletion_lease_and_completion_boundaries
}

pub fn destructive_work_requires_the_exact_live_fence(requested: u64) {
    let current = live_erasure_fence(true, Some((requested, true)), requested);
    let expired = live_erasure_fence(true, Some((requested, false)), requested);
    let absent = live_erasure_fence(true, None, requested);
    let stale = live_erasure_fence(true, Some((3, true)), 4);
    assert(current && !expired && !absent && !stale); // checks live_fence_rule as live-fence with destructive_work_requires_the_exact_live_fence in deletion_lease_and_completion_boundaries
}

pub fn deletion_completion_requires_a_proven_empty_final_scan() {
    let ready = completion_permitted(true, Some(true), true);
    let missing = completion_permitted(true, None, true);
    let retained = completion_permitted(true, Some(false), true);
    let early = completion_permitted(false, Some(true), true);
    assert(ready && !missing && !retained && !early); // checks completion_rule as completion with deletion_completion_requires_a_proven_empty_final_scan in deletion_lease_and_completion_boundaries
}

pub fn checkpoint_requires_two_minutes_and_the_committed_identity() {
    let valid = CompletionDrain {
        started_at_ms: 1,
        deadline_at_ms: 120_001,
        deadline_reached_at_ms: 120_002,
        qualified_minimum_ms: 120_000,
    };
    let early = CompletionDrain {
        started_at_ms: 1,
        deadline_at_ms: 120_000,
        deadline_reached_at_ms: 120_002,
        qualified_minimum_ms: 119_999,
    };
    let accepted = completion_evidence_matches("own", "own", true, true, valid, Some(120_002), 0);
    let short = completion_evidence_matches("own", "own", true, true, early, Some(120_002), 0);
    let foreign = completion_evidence_matches("own", "other", true, true, CompletionDrain {
        started_at_ms: 1,
        deadline_at_ms: 120_001,
        deadline_reached_at_ms: 120_002,
        qualified_minimum_ms: 120_000,
    }, Some(120_002), 0);
    assert(accepted && !short && !foreign); // checks completion_evidence_rule as completion-evidence with checkpoint_requires_two_minutes_and_the_committed_identity in checkpoint_admission_binds_committed_receipt_and_fence
}

pub fn accepted_checkpoint_observation_is_between_deadline_and_commit(drain: CompletionDrain, committed: i64) {
    let accepted = completion_evidence_matches("own", "own", true, true, drain, Some(committed), 0);
    assert(accepted ==> drain.deadline_at_ms <= drain.deadline_reached_at_ms <= committed);
}

pub fn live_and_completed_receipts_require_different_identity_fields() {
    let live = receipt_identity_matches(true, true, true, "own", Some("own"), Some("own"));
    let other = receipt_identity_matches(true, true, true, "own", Some("own"), Some("other"));
    let completed = receipt_identity_matches(false, true, true, "own", None, None);
    let retained = receipt_identity_matches(false, true, true, "own", None, Some("own"));
    assert(live && !other && completed && !retained); // checks receipt_identity_rule as receipt-identity with live_and_completed_receipts_require_different_identity_fields in receipt_readback_refuses_foreign_subject_and_live_tombstone_identity
}

pub fn active_index_can_return_only_the_matching_digest(subject: &str, index: &str, well_formed: bool) {
    let matched = active_receipt_hash("own", "own", true);
    let foreign = active_receipt_hash("own", "other", true);
    let malformed = active_receipt_hash("own", "own", false);
    assert(matched.is_some() && matched->Some_0@ == "own"@ && foreign.is_none() && malformed.is_none()); // checks active_hash_rule as active-hash with active_index_can_return_only_the_matching_digest in active_index_refuses_mismatched_or_malformed_hashes
    let observed = active_receipt_hash(subject, index, well_formed);
    assert(observed.is_some() ==> well_formed && observed->Some_0@ == subject@ && subject@ == index@);
}

pub fn millisecond_conversion_is_exact_and_refuses_overflow(seconds: u64) {
    let last = receipt_millis(9_223_372_036_854_775);
    let first_outside = receipt_millis(9_223_372_036_854_776);
    assert(last == Some(9_223_372_036_854_775_000) && first_outside.is_none()); // checks receipt_millis_rule as receipt-millis with millisecond_conversion_is_exact_and_refuses_overflow in receipt_clock_conversion_preserves_milliseconds_and_refuses_overflow
    let observed = receipt_millis(seconds);
    assert(observed.is_some() ==> observed->Some_0 as int == seconds as int * 1_000);
}

pub fn changed_identity_requires_reload_before_content_redaction(identity: Redaction) {
    let changed = plan_reference_redaction(Redaction::Updated);
    let conflict = plan_reference_redaction(Redaction::Conflict);
    let waiting = plan_reference_redaction(Redaction::Waiting);
    let unchanged = plan_reference_redaction(Redaction::Unchanged);
    assert(changed == RedactionPlan::ReloadUpdatedRow && conflict == RedactionPlan::ReturnIdentityOutcome && waiting == RedactionPlan::ReturnIdentityOutcome && unchanged == RedactionPlan::UseOriginalRow); // checks redaction_plan_rule as redaction-plan with changed_identity_requires_reload_before_content_redaction in redaction_reloads_changed_identity_and_preserves_terminal_results
    let next = plan_reference_redaction(identity);
    assert(next == RedactionPlan::UseOriginalRow ==> identity != Redaction::Updated && identity != Redaction::Conflict && identity != Redaction::Waiting);
}

pub fn content_outcome_wins_only_when_it_changed_the_result(identity: Redaction) {
    let kept = reference_redaction_outcome(Redaction::Updated, Redaction::Unchanged);
    let superseded = reference_redaction_outcome(Redaction::Updated, Redaction::Conflict);
    assert(kept == Redaction::Updated && superseded == Redaction::Conflict); // checks redaction_outcome_rule as redaction-outcome with content_outcome_wins_only_when_it_changed_the_result in redaction_reloads_changed_identity_and_preserves_terminal_results
    let unchanged = reference_redaction_outcome(identity, Redaction::Unchanged);
    assert(unchanged == identity);
}

pub fn all_native_retirement_evidence_fields_refuse_legacy_admission() {
    let fields = retirement_evidence_fields();
    assert(fields@ == seq!["retirement_seal", "retirement_expected_debt_groups", "retirement_no_effect_proofs", "retirement_preemption"]); // checks retirement_evidence_fields_rule as retirement-evidence-fields with all_native_retirement_evidence_fields_refuse_legacy_admission in retirement_lease_requires_consistent_native_custody
}

pub fn retirement_lease_wins_and_other_evidence_requires_it(token: u64) {
    let retire = select_retirement_lease(Some((token, true)), [false, false, true, false], true);
    let legacy = select_retirement_lease(None::<(u64, bool)>, [false; 4], true);
    let missing = select_retirement_lease(None::<(u64, bool)>, [false, false, true, false], false);
    let unrelated = select_retirement_lease(Some((7, false)), [false; 4], true);
    assert(retire == Ok(Some(token)) && legacy == Ok(None) && missing.is_err() && unrelated.is_err()); // checks retirement_lease_rule as retirement-lease with retirement_lease_wins_and_other_evidence_requires_it in retirement_lease_requires_consistent_native_custody
    let literal = select_retirement_lease(Some((11u64, true)), [false; 4], false);
    assert(literal == Ok(Some(11u64)));
}

pub fn only_fresh_due_claims_advance_the_fence() {
    let claim = admit_erasure_revision(8, 8, 9, 5, 6, Some(true));
    let commit = admit_erasure_revision(8, 8, 9, 5, 5, None);
    let early = admit_erasure_revision(8, 8, 9, 5, 6, Some(false));
    let stale = admit_erasure_revision(8, 7, 9, 5, 6, Some(true));
    let exhausted = admit_erasure_revision(8, 7, 9, u64::MAX, 0, Some(false));
    assert(claim == RevisionAdmission::Allowed && commit == RevisionAdmission::Allowed && early == RevisionAdmission::Conflict && stale == RevisionAdmission::Conflict && exhausted == RevisionAdmission::Invalid); // checks revision_admission_rule as revision-admission with only_fresh_due_claims_advance_the_fence in receipt_writes_distinguish_conflict_from_fence_exhaustion
}

pub fn progress_readback_requires_same_revision_and_body(revision: u64, stored: u64, body: &str, observed: &str) {
    let exact = progress_readback_matches(9, 9, "progress", "progress");
    let stale = progress_readback_matches(9, 8, "progress", "progress");
    let foreign = progress_readback_matches(9, 9, "progress", "other");
    assert(exact && !stale && !foreign); // checks progress_readback_rule as progress-readback with progress_readback_requires_same_revision_and_body in erasure_recovery_requires_exact_commit_and_checkpoint
    let accepted = progress_readback_matches(revision, stored, body, observed);
    assert(accepted ==> stored == revision && observed@ == body@);
}

pub fn completed_readback_requires_same_time_and_body(committed: &str, stored: &str, body: &str, observed: &str) {
    let exact = completion_readback_matches("time", "time", "done", "done");
    let stale = completion_readback_matches("time", "past", "done", "done");
    let foreign = completion_readback_matches("time", "time", "done", "other");
    assert(exact && !stale && !foreign); // checks completion_readback_rule as completion-readback with completed_readback_requires_same_time_and_body in erasure_recovery_requires_exact_commit_and_checkpoint
    let accepted = completion_readback_matches(committed, stored, body, observed);
    assert(accepted ==> stored@ == committed@ && observed@ == body@);
}

pub fn a_nonfinal_erasure_stage_can_advance_only_once(order: [u64; 7], current: usize) {
    let last_transition = next_erasure_step([1u64, 2, 3, 4, 5, 6, 7], 5);
    let terminal = next_erasure_step([1u64, 2, 3, 4, 5, 6, 7], 6);
    assert(last_transition == Some(7u64) && terminal.is_none()); // checks next_erasure_step_rule as next-erasure-step with a_nonfinal_erasure_stage_can_advance_only_once in only_the_immediate_successor_can_advance
    let result = next_erasure_step(order, current);
    assert(result.is_some() ==> current < 6 && result->Some_0 == order@[current as int + 1]);
}

pub fn claimed_usage_cannot_be_erased_before_delivery() {
    let disabled_unclaimed = usage_delivery_pending(None, false, false);
    let disabled_claimed = usage_delivery_pending(None, false, true);
    let delivered = usage_delivery_pending(Some(true), true, true);
    let enabled = usage_delivery_pending(Some(false), true, false);
    assert(!disabled_unclaimed && disabled_claimed && !delivered && enabled); // checks usage_delivery_rule as usage-delivery with claimed_usage_cannot_be_erased_before_delivery in delivery_hold_survives_a_disabled_biller
}

pub fn a_retired_purge_claim_carries_the_observed_deadline() {
    let admitted = retired_purge_deadline(true, true, true, true, Some("deadline"));
    let wrong_owner = retired_purge_deadline(true, false, true, true, Some("deadline"));
    let unsealed = retired_purge_deadline(true, true, false, true, Some("deadline"));
    let missing_deadline = retired_purge_deadline(true, true, true, true, None);
    assert(admitted == Some("deadline") && wrong_owner.is_none() && unsealed.is_none() && missing_deadline.is_none()); // checks retired_purge_lease_rule as retired-purge-lease with a_retired_purge_claim_carries_the_observed_deadline in scheduled_purge_keeps_the_original_deadline_and_custody
}

pub fn only_concrete_sandbox_resource_ids_protect_attribution() {
    let accepted_bytes = [45u8];
    let encoded_bytes = [37u8];
    assert(accepted_bytes@ == seq![45u8]);
    assert(encoded_bytes@ == seq![37u8]);
    let accepted = sandbox_activity_id_admitted("resource", &accepted_bytes);
    let encoded = sandbox_activity_id_admitted("resource", &encoded_bytes);
    let empty_bytes: [u8; 0] = [];
    let empty = sandbox_activity_id_admitted("resource", &empty_bytes);
    let other = sandbox_activity_id_admitted("user", &accepted_bytes);
    assert(accepted && !encoded && !empty && !other); // checks sandbox_activity_id_rule as sandbox-activity-id with only_concrete_sandbox_resource_ids_protect_attribution in activity_protection_accepts_only_concrete_sandbox_resources
}

pub fn the_final_channel_marker_alone_holds_removal() {
    let no_marker = retained_channel_marker([false; 8]);
    let final_marker = retained_channel_marker([false, false, false, false, false, false, false, true]);
    assert(!no_marker && final_marker); // checks retained_channel_marker_rule as channel-marker-presence with the_final_channel_marker_alone_holds_removal in channel_markers_hold_removal_even_when_null
}

pub fn channel_exclusion_carries_every_retention_field() {
    let fields = channel_marker_fields();
    assert(fields@ == seq!["channel_creation", "channel_provisioning", "channel_home_provenance", "channel_home_prepare_evidence", "channel_retirement", "channel_storage_retention", "channel_history_seal", "channel_retirement_finalization"]); // checks channel_marker_fields_rule as channel-marker-fields with channel_exclusion_carries_every_retention_field in channel_markers_hold_removal_even_when_null
}

pub fn profile_source_plan_pins_platform_defaults_and_worker_revisions() {
    let plan = sources();
    assert(plan@.len() == 9 && plan@[8].0 == "platform_settings" && plan@[8].1.is_none() && plan@[8].2@ == seq!["settings.defaults"] && plan@[7].0 == "event_worker_profile_revisions" && plan@[7].2@[5] == "record.profiles.agent"); // checks profile_sources_rule as profile-sources with profile_source_plan_pins_platform_defaults_and_worker_revisions in profile_reference_scan_has_exact_sources
}

pub fn legacy_credentials_are_checked_before_purge_qualification() {
    let sealed = plan_purge_qualification(true, None);
    let legacy = plan_purge_qualification(false, None);
    let held = plan_purge_qualification(false, Some(true));
    let released = plan_purge_qualification(false, Some(false));
    assert(sealed == PurgeQualification::QualifyRetirement && legacy == PurgeQualification::ReadLegacyCredentialCustody && held == PurgeQualification::Blocked && released == PurgeQualification::QualifyRetirement); // checks purge_qualification_rule as purge-qualification with legacy_credentials_are_checked_before_purge_qualification in retirement_qualification_orders_credential_evidence
}

pub fn unsettled_retirement_credentials_need_a_positive_fence() {
    let ready = plan_retirement_credentials(false, None);
    let missing = plan_retirement_credentials(true, None);
    let zero = plan_retirement_credentials(true, Some(0));
    let one = plan_retirement_credentials(true, Some(1));
    assert(ready == RetirementCredentials::CheckOtherDebts && missing == RetirementCredentials::Blocked && zero == RetirementCredentials::Blocked && one == RetirementCredentials::ReadLateKey); // checks retirement_credentials_rule as retirement-credentials with unsettled_retirement_credentials_need_a_positive_fence in retirement_qualification_orders_credential_evidence
}

pub fn digest_binding_includes_the_commit_time_in_its_own_segment(id: &str, committed: &str, evidence: &str) {
    let segments = completion_digest_segments(id, committed, evidence);
    assert(segments@ == seq!["account-erasure-drain-completion-v1\0", id, "\0", committed, "\0", evidence]); // checks completion_digest_segments_rule as completion-digest-segments with digest_binding_includes_the_commit_time_in_its_own_segment in completion_digest_preserves_wire_framing
    let literal = completion_digest_segments("receipt", "time", "payload");
    assert(literal@[1] == "receipt" && literal@[3] == "time" && literal@[5] == "payload");
}

pub fn an_erasure_session_authorizes_only_its_own_subject() {
    let owner = erasure_owner_session_matches("owner", Some("owner"));
    let other = erasure_owner_session_matches("owner", Some("other"));
    let absent = erasure_owner_session_matches("owner", None);
    assert(owner && !other && !absent); // checks erasure_owner_session_rule as erasure-owner-session with an_erasure_session_authorizes_only_its_own_subject in account_erasure_admission_orders_owner_consent_key_and_replay
}

pub fn owner_authority_and_acknowledgement_precede_key_admission() {
    let denied = admit_erasure_request(false, false, false);
    let missing_ack = admit_erasure_request(true, false, false);
    let bad_key = admit_erasure_request(true, true, false);
    let allowed = admit_erasure_request(true, true, true);
    assert(denied == ErasureRequestAdmission::RequiresOwnerSession && missing_ack == ErasureRequestAdmission::AcknowledgementRequired && bad_key == ErasureRequestAdmission::InvalidIdempotencyKey && allowed == ErasureRequestAdmission::Allowed); // checks erasure_request_admission_rule as erasure-request-admission with owner_authority_and_acknowledgement_precede_key_admission in account_erasure_admission_orders_owner_consent_key_and_replay
}

pub fn disabled_erasure_replays_only_the_prior_receipt(existing: u64) {
    let replay = plan_erasure_request(Some(existing), false);
    let disabled = plan_erasure_request(None::<u64>, false);
    let enabled = plan_erasure_request(None::<u64>, true);
    assert(replay == ErasureRequestPlan::Replay(existing) && disabled == ErasureRequestPlan::Unavailable && enabled == ErasureRequestPlan::Start); // checks erasure_request_plan_rule as erasure-request-plan with disabled_erasure_replays_only_the_prior_receipt in account_erasure_admission_orders_owner_consent_key_and_replay
    let literal = plan_erasure_request(Some(17u64), false);
    assert(literal == ErasureRequestPlan::Replay(17u64));
}

}
