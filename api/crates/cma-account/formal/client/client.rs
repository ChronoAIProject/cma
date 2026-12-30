use cma_account::event_policy::*;
use cma_account::work_policy::*;
use cma_account::audit_policy::*;
use cma_account::retirement_policy::*;
use cma_account::reference_policy::*;
use cma_account::erasure::*;
use cma_account::profile_sources::sources;
use cma_account::store_policy::*;
use cma_account::worker_policy::*;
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

pub fn purge_requires_the_current_retired_revision_without_debt(revision: u64, expected: u64, retired: bool, revocations_clear: bool, grace_elapsed: bool) {
    let ready = purge_snapshot_admitted(3, 3, true, true, true);
    let stale = purge_snapshot_admitted(4, 3, true, true, true);
    let active = purge_snapshot_admitted(3, 3, false, true, true);
    let owed = purge_snapshot_admitted(3, 3, true, false, true);
    let early = purge_snapshot_admitted(3, 3, true, true, false);
    let admitted = purge_snapshot_admitted(revision, expected, retired, revocations_clear, grace_elapsed);
    assert((ready && !stale && !active && !owed && !early) && (admitted ==> revision == expected && retired && revocations_clear && grace_elapsed)); // checks purge_snapshot_rule as purge-snapshot with purge_requires_the_current_retired_revision_without_debt in purge_requires_retired_revision_grace_and_settled_revocations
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
    let zero = retirement_parent_field(Some(0u64));
    assert((present == ParentFence::Equals(observed) && absent == ParentFence::Absent) && (zero == ParentFence::Equals(0u64))); // checks parent_fence_rule as parent-field with parent_fence_distinguishes_missing_and_observed_fields in parent_fences_keep_presence_and_exact_value
}

pub fn exactly_one_retirement_parent_must_match() {
    let absent = retirement_parent_fenced(0);
    let matched = retirement_parent_fenced(1);
    let ambiguous = retirement_parent_fenced(2);
    assert(!absent && matched && !ambiguous); // checks parent_match_rule as parent-match with exactly_one_retirement_parent_must_match in parent_fences_keep_presence_and_exact_value
}

pub fn the_parent_fence_carries_the_claim_and_credential_fields(claim: &str) {
    let plan = retirement_parent_fields(claim);
    let literal = retirement_parent_fields("fixture_claim");
    assert((plan@[3] == claim && plan@[4] == "credential_issuance_fence") && (literal@ == seq!["retirement_seal", "retirement_expected_debt_groups", "purge_after", "fixture_claim", "credential_issuance_fence"])); // checks parent_fields_rule as parent-fields with the_parent_fence_carries_the_claim_and_credential_fields in parent_fences_keep_presence_and_exact_value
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

pub fn checkpoint_requires_two_minutes_and_the_committed_identity(drain: CompletionDrain, committed: i64) {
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
    let observed = completion_evidence_matches("own", "own", true, true, drain, Some(committed), 0);
    assert((accepted && !short && !foreign) && (observed ==> drain.deadline_at_ms <= drain.deadline_reached_at_ms <= committed)); // checks completion_evidence_rule as completion-evidence with checkpoint_requires_two_minutes_and_the_committed_identity in checkpoint_admission_binds_committed_receipt_and_fence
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
    let next = plan_reference_redaction(identity);
    assert((changed == RedactionPlan::ReloadUpdatedRow && conflict == RedactionPlan::ReturnIdentityOutcome && waiting == RedactionPlan::ReturnIdentityOutcome && unchanged == RedactionPlan::UseOriginalRow) && (next == RedactionPlan::UseOriginalRow ==> identity != Redaction::Updated && identity != Redaction::Conflict && identity != Redaction::Waiting)); // checks redaction_plan_rule as redaction-plan with changed_identity_requires_reload_before_content_redaction in redaction_reloads_changed_identity_and_preserves_terminal_results
}

pub fn content_outcome_wins_only_when_it_changed_the_result(identity: Redaction) {
    let kept = reference_redaction_outcome(Redaction::Updated, Redaction::Unchanged);
    let superseded = reference_redaction_outcome(Redaction::Updated, Redaction::Conflict);
    let unchanged = reference_redaction_outcome(identity, Redaction::Unchanged);
    assert((kept == Redaction::Updated && superseded == Redaction::Conflict) && (unchanged == identity)); // checks redaction_outcome_rule as redaction-outcome with content_outcome_wins_only_when_it_changed_the_result in redaction_reloads_changed_identity_and_preserves_terminal_results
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
    let accepted = completion_readback_matches(committed, stored, body, observed);
    assert((exact && !stale && !foreign) && (accepted ==> stored@ == committed@ && observed@ == body@)); // checks completion_readback_rule as completion-readback with completed_readback_requires_same_time_and_body in erasure_recovery_requires_exact_commit_and_checkpoint
}

pub fn a_nonfinal_erasure_stage_can_advance_only_once(order: [u64; 7], current: usize) {
    let last_transition = next_erasure_step([1u64, 2, 3, 4, 5, 6, 7], 5);
    let terminal = next_erasure_step([1u64, 2, 3, 4, 5, 6, 7], 6);
    let result = next_erasure_step(order, current);
    assert((last_transition == Some(7u64) && terminal.is_none()) && (result.is_some() ==> current < 6 && result->Some_0 == order@[current as int + 1])); // checks next_erasure_step_rule as next-erasure-step with a_nonfinal_erasure_stage_can_advance_only_once in only_the_immediate_successor_can_advance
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
    let literal = completion_digest_segments("receipt", "time", "payload");
    assert((segments@ == seq!["account-erasure-drain-completion-v1\0", id, "\0", committed, "\0", evidence]) && (literal@[1] == "receipt" && literal@[3] == "time" && literal@[5] == "payload")); // checks completion_digest_segments_rule as completion-digest-segments with digest_binding_includes_the_commit_time_in_its_own_segment in completion_digest_preserves_wire_framing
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
    let literal = plan_erasure_request(Some(17u64), false);
    assert((replay == ErasureRequestPlan::Replay(existing) && disabled == ErasureRequestPlan::Unavailable && enabled == ErasureRequestPlan::Start) && (literal == ErasureRequestPlan::Replay(17u64))); // checks erasure_request_plan_rule as erasure-request-plan with disabled_erasure_replays_only_the_prior_receipt in account_erasure_admission_orders_owner_consent_key_and_replay
}

pub fn zero_scan_requires_a_well_formed_empty_key_observation(records: &[u64], objects: u64, homes: usize, keys: u64) {
    let counts = [0u64, 0u64];
    let clean = residue_is_zero(&counts, 0, 0, 0, Some(0));
    let missing = residue_is_zero(&counts, 0, 0, 0, None);
    let remaining = residue_is_zero(&counts, 0, 0, 1, Some(0));
    let rows = residue_is_zero(&[0u64, 1], 0, 0, 0, Some(1));
    assert(clean && !missing && !remaining && !rows); // checks residue_is_zero_rule as residue-zero with zero_scan_requires_a_well_formed_empty_key_observation in residue_holds_completion_on_every_nonempty_class_or_missing_key_time
    let zero = residue_is_zero(records, objects, homes, keys, Some(1));
    assert(zero ==> objects == 0 && homes == 0 && keys == 0);
    assert(zero ==> forall|i: int| 0 <= i < records.len() ==> #[trigger] records@[i] == 0);
}

pub fn completion_scrubs_even_the_pending_key_inventory(mut inventory: ErasureInventory) {
    inventory.pending_key_ids = vec!["pending".to_string()];
    inventory.sandboxes = vec!["sandbox".to_string()];
    let ghost counts = inventory.counts;
    scrub_inventory(&mut inventory);
    assert(inventory.pending_key_ids@.len() == 0 && inventory.sandboxes@.len() == 0 // checks scrub_inventory_rule as scrub-inventory with completion_scrubs_even_the_pending_key_inventory in completion_scrubs_each_personal_inventory_without_losing_aggregate_counts
        && inventory.counts == counts);
}

pub fn completed_receipt_releases_subject_and_lease_authority() {
    let mut subject = Some(1u64);
    let mut active = Some(2u64);
    let mut block = Some(3u64);
    let mut lease = Some(4u64);
    let mut completed = None;
    let mut expires = None;
    let mut recheck = None;
    completed_erasure(
        ErasureCompletionTimes {
            completed_at: "commit", expire_at: "expiry".to_string(), reverify_at: "recheck".to_string(),
        },
        &mut subject, &mut active, &mut block, &mut lease, &mut completed, &mut expires, &mut recheck,
    );
    assert(subject.is_none() && active.is_none() && block.is_none() && lease.is_none() && completed.is_some() && completed->Some_0@ == "commit"@ && expires.is_some() && expires->Some_0@ == "expiry"@ && recheck.is_some() && recheck->Some_0@ == "recheck"@); // checks completed_erasure_rule as completed-erasure with completed_receipt_releases_subject_and_lease_authority in completion_scrubs_each_personal_inventory_without_losing_aggregate_counts
}

pub fn uncertain_worker_commits_require_readback_before_publication(error: u64) {
    let uncertain = plan_worker_commit(Err((17u64, false, true)));
    let lost = plan_worker_commit(Err((17u64, true, false)));
    let confirmed = plan_worker_commit::<u64>(Ok(()));
    let refused = plan_worker_commit(Err((error, false, false)));
    assert(uncertain == WorkerCommit::ReadBack && lost == WorkerCommit::Lost && confirmed == WorkerCommit::Confirmed && refused == WorkerCommit::Refused(error)); // checks worker_commit_rule as worker-commit with uncertain_worker_commits_require_readback_before_publication in worker_publication_requires_exact_commit_and_completion
}

pub fn lost_commits_never_publish_a_completion(id: u64) {
    let lost = plan_worker_publication(id, false, true);
    let confirmed = plan_worker_publication(id, true, true);
    let ordinary = plan_worker_publication(3u64, true, false);
    assert(lost == WorkerPublication::Lost(id) && confirmed == WorkerPublication::PublishCompletionThenAcknowledge(id) && ordinary == WorkerPublication::Acknowledge(3u64)); // checks worker_publication_rule as worker-publication with lost_commits_never_publish_a_completion in worker_publication_requires_exact_commit_and_completion
}

pub fn only_a_clean_scan_with_its_checkpoint_can_complete(evidence: u64) {
    let clean = plan_final_scan(true, Some(evidence));
    let missing = plan_final_scan(true, None::<u64>);
    let residue = plan_final_scan(false, None::<u64>);
    let inconsistent = plan_final_scan(false, Some(5u64));
    assert(clean == FinalScan::Complete(evidence) && missing == FinalScan::Invalid && residue == FinalScan::BlockOnResidue && inconsistent == FinalScan::Invalid); // checks final_scan_rule as final-scan with only_a_clean_scan_with_its_checkpoint_can_complete in worker_publication_requires_exact_commit_and_completion
}

pub fn renewal_does_not_advance_the_audit_sequence() {
    let mut rev = 3u64;
    let mut event = u64::MAX;
    let renewed = advance_erasure_counters(&mut rev, &mut event, false);
    let audit_refused = advance_erasure_counters(&mut rev, &mut event, true);
    assert(renewed && !audit_refused && rev == 4 && event == u64::MAX); // checks erasure_counter_rule as erasure-counters with renewal_does_not_advance_the_audit_sequence in deletion_counters_and_retry_keep_exact_boundaries
    let mut rev = 5u64;
    let mut event = 2u64;
    let wrote = advance_erasure_counters(&mut rev, &mut event, true);
    assert(wrote && rev == 6 && event == 3);
}

pub fn retry_starts_at_two_seconds_saturates_and_refuses_overflow() {
    proof { reveal_with_fuel(erasure_retry_power, 10); }
    let first = next_erasure_retry(0);
    let before_cap = next_erasure_retry(6);
    let cap = next_erasure_retry(8);
    let exhausted = next_erasure_retry(u32::MAX);
    assert(first == Some((1u32, 2u64)) && before_cap == Some((7u32, 128u64)) && cap == Some((9u32, 256u64)) && exhausted.is_none()); // checks erasure_retry_rule as erasure-retry with retry_starts_at_two_seconds_saturates_and_refuses_overflow in deletion_counters_and_retry_keep_exact_boundaries
}

pub fn a_renewal_must_retain_both_the_lease_fence_and_token() {
    let same = receipt_lease_matches(Some("old"), Some(7), Some(ReceiptLeaseIdentity { token: "old", fence: 7 }));
    let foreign = receipt_lease_matches(Some("old"), Some(7), Some(ReceiptLeaseIdentity { token: "new", fence: 7 }));
    let stale = receipt_lease_matches(Some("old"), Some(7), Some(ReceiptLeaseIdentity { token: "old", fence: 6 }));
    let release = receipt_lease_matches(Some("old"), Some(7), None);
    assert(same && !foreign && !stale && release); // checks receipt_lease_rule as receipt-lease with a_renewal_must_retain_both_the_lease_fence_and_token in durable_receipt_rejects_foreign_lease_and_event
}

pub fn durable_events_cannot_gap_or_belong_to_another_receipt() {
    let aligned = [ReceiptAuditIdentity { deletion_id: "receipt", sequence: 9 }];
    let foreign = [ReceiptAuditIdentity { deletion_id: "other", sequence: 9 }];
    let gap = [ReceiptAuditIdentity { deletion_id: "receipt", sequence: 10 }];
    let same = receipt_audit_sequence_matches("receipt", 8, 9, &aligned);
    let wrong = receipt_audit_sequence_matches("receipt", 8, 9, &foreign);
    let skipped = receipt_audit_sequence_matches("receipt", 8, 9, &gap);
    assert(same && !wrong && !skipped); // checks receipt_audit_sequence_rule as receipt-audit-sequence with durable_events_cannot_gap_or_belong_to_another_receipt in durable_receipt_rejects_foreign_lease_and_event
}

pub fn exact_replay_precedes_reuse_of_an_active_receipt() {
    let exact = existing_erasure_receipt(Some(3u64), Some(5u64));
    let active = existing_erasure_receipt(None, Some(5u64));
    let fresh = existing_erasure_receipt::<u64>(None, None);
    assert(exact == Some(3u64) && active == Some(5u64) && fresh.is_none()); // checks receipt_reuse_rule as receipt-reuse with exact_replay_precedes_reuse_of_an_active_receipt in durable_receipt_rejects_foreign_lease_and_event
}

pub fn receipt_schema_refusal_precedes_missing_identity() {
    let unsupported = plan_receipt_header(None, 1, None::<u64>);
    let missing = plan_receipt_header(Some(1), 1, None::<u64>);
    let exact = plan_receipt_header(Some(1), 1, Some(6u64));
    assert(unsupported == ReceiptHeader::UnsupportedSchema && missing == ReceiptHeader::MissingIdentity && exact == ReceiptHeader::Decode(6u64)); // checks receipt_header_rule as receipt-header with receipt_schema_refusal_precedes_missing_identity in receipt_schema_and_replay_keys_refuse_in_order
}

pub fn replay_keys_refuse_one_malformed_item_and_keep_all_other_order() {
    let valid = [Some("second"), Some("first"), Some("second")];
    let invalid = [Some("second"), None, Some("first")];
    let keys = project_replay_keys(&valid);
    let refused = project_replay_keys(&invalid);
    assert(keys.is_some() && keys->Some_0@.len() == 3 && keys->Some_0@[0]@ == "second"@ && keys->Some_0@[1]@ == "first"@ && keys->Some_0@[2]@ == "second"@ && refused.is_none()); // checks replay_key_projection_rule as receipt-replay-keys with replay_keys_refuse_one_malformed_item_and_keep_all_other_order in receipt_schema_and_replay_keys_refuse_in_order
}

pub fn refused_steps_keep_progress_and_final_scan_is_step_specific(checkpoint: u64) {
    let refused = plan_step_effect::<u64, u64, u64, (u64, u64, Option<u64>), u64, u64>(
        false, EffectResult::Refused((2, 3, Some(checkpoint))));
    let progress = plan_step_effect::<u64, _, u64, u64, u64, u64>(true, EffectResult::Progressed(8u64));
    let illegal_scan = plan_step_effect::<u64, u64, _, u64, u64, u64>(false, EffectResult::Verified(9u64));
    let illegal_inventory = plan_step_effect::<_, u64, u64, u64, u64, u64>(true, EffectResult::Inventoried(10u64));
    let inventory = plan_step_effect::<_, u64, u64, u64, u64, u64>(false, EffectResult::Inventoried(10u64));
    assert(refused == EffectPlan::SaveInventoryThenBlock((2, 3, Some(checkpoint))) // checks step_effect_rule as step-effect with refused_steps_keep_progress_and_final_scan_is_step_specific in worker_refusal_keeps_its_inventory_and_checkpoint
        && progress == EffectPlan::SaveInventoryThenDefer(8u64)
        && illegal_scan == EffectPlan::Invalid && illegal_inventory == EffectPlan::Invalid
        && inventory == EffectPlan::SaveInventoryThenAdvance(10u64));
}

pub fn renewal_commit_conflict_loses_the_claim_and_other_failures_keep_the_error() {
    let switched = plan_renewal::<u64, u64>(true, Ok(11u64));
    let conflict = plan_renewal::<u64, u64>(true, Err((13u64, false, true)));
    let stale = plan_renewal::<u64, u64>(false, Err((14u64, true, false)));
    let local_conflict = plan_renewal::<u64, u64>(false, Err((13u64, false, true)));
    let store_error = plan_renewal::<u64, u64>(true, Err((15u64, false, false)));
    assert(switched == RenewalPlan::Continue(11u64) && conflict == RenewalPlan::Lost // checks renewal_plan_rule as renewal-plan with renewal_commit_conflict_loses_the_claim_and_other_failures_keep_the_error in worker_renewal_classifies_store_conflict_without_accepting_it
        && stale == RenewalPlan::Lost && local_conflict == RenewalPlan::Refused(13u64)
        && store_error == RenewalPlan::Refused(15u64));
}

pub fn receipt_token_must_match_outside_a_claim() {
    let exact = receipt_write_authority(false, Some("same"), Some("same"));
    let foreign = receipt_write_authority(false, Some("same"), Some("else"));
    let absent = receipt_write_authority(false, None, None);
    let omitted = receipt_write_authority(false, Some("same"), None);
    let claim = receipt_write_authority(true, Some("same"), None);
    assert(exact && !foreign && !omitted && absent && claim); // checks receipt_write_authority_rule as receipt-write-authority with receipt_token_must_match_outside_a_claim in durable_receipt_rejects_foreign_lease_and_event
}

pub fn elapsed_or_inactive_lease_is_stale_even_with_its_token() {
    let elapsed = receipt_lease_time(true, Some(false));
    let malformed = receipt_lease_time(false, None);
    let inactive = receipt_lease_time(false, Some(true));
    let live = receipt_lease_time(true, Some(true));
    assert(elapsed == ReceiptLeaseTime::Stale && malformed == ReceiptLeaseTime::Malformed // checks receipt_lease_time_rule as receipt-lease-time with elapsed_or_inactive_lease_is_stale_even_with_its_token in durable_receipt_rejects_foreign_lease_and_event
        && inactive == ReceiptLeaseTime::Stale && live == ReceiptLeaseTime::Live);
}

pub fn confirmed_record_still_requires_its_intended_progress(progress: u64) {
    let exact = plan_receipt_readback(true, Some(progress));
    let mismatched = plan_receipt_readback(false, Some(17u64));
    let without_checkpoint = plan_receipt_readback::<u64>(true, None);
    let changed_without_checkpoint = plan_receipt_readback::<u64>(false, None);
    assert(exact == ReceiptReadback::ReadProgress(progress) && mismatched == ReceiptReadback::Different // checks receipt_readback_rule as receipt-readback with confirmed_record_still_requires_its_intended_progress in durable_receipt_rejects_foreign_lease_and_event
        && without_checkpoint == ReceiptReadback::ExactWithoutProgress
        && changed_without_checkpoint == ReceiptReadback::Different);
}

pub fn latest_receipt_orders_by_active_then_time_then_id(requested: &str, receipt: &str) {
    let active = receipt_rank(true, requested, receipt);
    let completed = receipt_rank(false, "later", "other");
    assert(active.0 && active.1@ == requested@ && active.2@ == receipt@ // checks receipt_rank_rule as receipt-rank with latest_receipt_orders_by_active_then_time_then_id in receipt_lookup_prefers_active_then_time_then_id
        && !completed.0 && completed.1@ == "later"@ && completed.2@ == "other"@);
}

pub fn author_redaction_keeps_other_subjects_and_retains_receipt_identity() {
    let share = plan_document_reference(DocumentReference::Share, true);
    let comment = plan_document_reference(DocumentReference::Comment, true);
    let receipt = plan_document_reference(DocumentReference::ReceiptComment, true);
    let other = plan_document_reference(DocumentReference::Comment, false);
    assert(share == DocumentReferenceEdit::Remove && comment == DocumentReferenceEdit::Remove // checks document_reference_edit_rule as document-reference-edit with author_redaction_keeps_other_subjects_and_retains_receipt_identity in redaction_leaves_other_authors_and_text_intact
        && receipt == DocumentReferenceEdit::ClearTextAndReplaceAuthor && other == DocumentReferenceEdit::Keep);
}

pub fn audit_retains_original_tombstone_and_live_edit_advances_one_revision(audit: u64) {
    let deleted = plan_document_redaction_write(Some(audit), u64::MAX);
    let live = plan_document_redaction_write::<u64>(None, 3);
    let exhausted = plan_document_redaction_write::<u64>(None, u64::MAX);
    assert(deleted == DocumentRedactionWrite::ReplaceAudit(audit) // checks document_redaction_write_rule as document-redaction-write with audit_retains_original_tombstone_and_live_edit_advances_one_revision in redaction_leaves_other_authors_and_text_intact
        && live == (DocumentRedactionWrite::CompareAndReplaceLive { expected: 3, next: 4 })
        && exhausted == DocumentRedactionWrite::RevisionExhausted);
}

pub fn native_retirement_requires_shard_and_custody(lease: u64) {
    let legacy = plan_retirement_parent::<u64>(None, 4);
    let matching = plan_retirement_parent(Some(RetirementParent { lease, custody_ready: true, shard: Some(4) }), 4);
    let wrong_shard = plan_retirement_parent(Some(RetirementParent { lease: 99u64, custody_ready: true, shard: Some(3) }), 4);
    let retained = plan_retirement_parent(Some(RetirementParent { lease: 99u64, custody_ready: false, shard: Some(4) }), 4);
    assert(legacy == RetirementAdmission::Ready && matching == RetirementAdmission::CheckSeal(lease) // checks retirement_parent_rule as retirement-parent with native_retirement_requires_shard_and_custody in retirement_qualification_requires_exact_retained_authority
        && wrong_shard == RetirementAdmission::Blocked && retained == RetirementAdmission::Blocked);
}

pub fn unsettled_debt_does_not_clear_retirement(keys: u64) {
    let wrong_kind = plan_retirement_reference::<u64>(RetirementReference::Adopted { prepared_adoption: false, settled: Some(true) });
    let adopted = plan_retirement_reference::<u64>(RetirementReference::Adopted { prepared_adoption: true, settled: None });
    let unresolved = plan_retirement_reference::<u64>(RetirementReference::Adopted { prepared_adoption: true, settled: Some(false) });
    let supplements = plan_retirement_reference(RetirementReference::Supplemental { keys: Some(keys), settled: None });
    let pending = plan_retirement_reference(RetirementReference::Supplemental { keys: Some(17u64), settled: Some(false) });
    let clear = plan_retirement_reference(RetirementReference::Supplemental { keys: Some(17u64), settled: Some(true) });
    assert(wrong_kind == RetirementReferenceAction::Blocked && adopted == RetirementReferenceAction::ReadAdopted // checks retirement_reference_rule as retirement-reference with unsettled_debt_does_not_clear_retirement in retirement_qualification_requires_exact_retained_authority
        && unresolved == RetirementReferenceAction::Blocked && supplements == RetirementReferenceAction::ReadSupplemental(keys)
        && pending == RetirementReferenceAction::Blocked && clear == RetirementReferenceAction::Cleared);
}

pub fn only_a_durable_supplement_can_defer_a_retirement(key: u64) {
    let found = plan_retirement_credential_action(RetirementCredentialObservation::LateKey(Some(key)));
    let missing = plan_retirement_credential_action::<u64>(RetirementCredentialObservation::LateKey(None));
    let stored = plan_retirement_credential_action(RetirementCredentialObservation::ScheduledSupplement(Some(19u64)));
    let unsaved = plan_retirement_credential_action::<u64>(RetirementCredentialObservation::ScheduledSupplement(None));
    assert(found == RetirementCredentialAction::ReadSealThenSchedule(key) && missing == RetirementCredentialAction::Blocked // checks retirement_credential_action_rule as retirement-credential-action with only_a_durable_supplement_can_defer_a_retirement in retirement_qualification_requires_exact_retained_authority
        && stored == RetirementCredentialAction::Deferred && unsaved == RetirementCredentialAction::Blocked);
}

pub fn the_approved_retirement_lease_is_the_only_one_reused(lease: u64) {
    let allowed = retirement_seal_permission(true, lease);
    let forbidden = retirement_seal_permission(false, 47u64);
    assert(allowed == Some(lease) && forbidden.is_none()); // checks retirement_seal_permission_rule as retirement-seal-permission with the_approved_retirement_lease_is_the_only_one_reused in retirement_qualification_requires_exact_retained_authority
}

pub fn the_ordinary_sweep_requires_the_absence_of_the_account_claim() {
    let exclusion = sandbox_claim_exclusion();
    assert(exclusion.0@ == "account_erasure_claim_v1"@ && exclusion.1@ == "$exists"@ && !exclusion.2); // checks sweep_exclusion_rule as sweep-exclusion with the_ordinary_sweep_requires_the_absence_of_the_account_claim in channel_markers_hold_removal_even_when_null
}

pub fn late_custody_requires_managed_issuance_after_other_slots_clear() {
    let eligible = late_credential_discovery_allowed(true, false, false, 0);
    let foreign = late_credential_discovery_allowed(false, false, false, 0);
    let current = late_credential_discovery_allowed(true, true, false, 0);
    let pending = late_credential_discovery_allowed(true, false, true, 0);
    let owed = late_credential_discovery_allowed(true, false, false, 1);
    assert(eligible && !foreign && !current && !pending && !owed); // checks late_credential_discovery_rule as late-credential-discovery with late_custody_requires_managed_issuance_after_other_slots_clear in retirement_qualification_requires_exact_retained_authority
}

pub fn late_custody_uses_the_retired_sandbox_owner() {
    let exact = late_credential_issuance_allowed(true, "owner", "owner");
    let other = late_credential_issuance_allowed(true, "other", "owner");
    let unaccepted = late_credential_issuance_allowed(false, "owner", "owner");
    assert(exact && !other && !unaccepted); // checks late_credential_issuance_rule as late-credential-issuance with late_custody_uses_the_retired_sandbox_owner in retirement_qualification_requires_exact_retained_authority
}

pub fn audit_captures_exactly_sandbox_bearing_subjects() {
    let archive = ErasureBlock::RetirementArchiveHold { sandbox_id: "archive".to_string() };
    let failure = ErasureBlock::SandboxRetirementFailed { sandbox_id: "failure".to_string() };
    let home = ErasureBlock::HomeNotFinal { sandbox_id: "home".to_string() };
    let billing = ErasureBlock::BillingSettlementPending;
    let from_archive = audit_subject(&archive);
    let from_failure = audit_subject(&failure);
    let from_home = audit_subject(&home);
    let from_billing = audit_subject(&billing);
    assert(from_archive.is_some() && from_archive->Some_0@ == "archive"@ // checks audit_subject_rule as audit-subject with audit_captures_exactly_sandbox_bearing_subjects in deletion_audit_removes_exactly_the_three_sandbox_ids
        && from_failure.is_some() && from_failure->Some_0@ == "failure"@
        && from_home.is_some() && from_home->Some_0@ == "home"@ && from_billing.is_none());
}

pub fn audit_digest_preserves_the_reason_tag_and_unrelated_payload() {
    let mut reason = ErasureBlock::HomeNotFinal { sandbox_id: "home".to_string() };
    let mut unrelated = ErasureBlock::CorruptRecord { collection: "agents".to_string() };
    replace_audit_subject(&mut reason, "digest".to_string());
    replace_audit_subject(&mut unrelated, "digest".to_string());
    assert((match reason { // checks audit_rewrite_rule as audit-rewrite with audit_digest_preserves_the_reason_tag_and_unrelated_payload in deletion_audit_removes_exactly_the_three_sandbox_ids
        ErasureBlock::HomeNotFinal { sandbox_id } => sandbox_id@ == "digest"@,
        _ => false,
    }) && (match unrelated {
        ErasureBlock::CorruptRecord { collection } => collection@ == "agents"@,
        _ => false,
    }));
}

pub fn renewal_updates_only_expiry_and_refuses_missing_authority() {
    let mut work = ErasureWork {
        ready_at: "due".to_string(), attempts: 2, next_fence: 8,
        lease: Some(ErasureLease { holder: "holder".to_string(), fence: 7, token: "token".to_string(), expires_at: "old".to_string() }),
    };
    let mut absent = first_work("when");
    let changed = renew_lease(&mut work, "new".to_string());
    let refused = renew_lease(&mut absent, "new".to_string());
    assert(changed && !refused && absent.lease.is_none() && work.next_fence == 8 && work.attempts == 2 // checks renew_lease_rule as renew-lease with renewal_updates_only_expiry_and_refuses_missing_authority in lease_writes_keep_the_exact_work_fields
        && work.ready_at@ == "due"@ && work.lease.is_some() && work.lease->Some_0.fence == 7
        && work.lease->Some_0.holder@ == "holder"@ && work.lease->Some_0.token@ == "token"@
        && work.lease->Some_0.expires_at@ == "new"@);
}

pub fn release_clears_only_authority_and_the_selected_schedule() {
    let mut work = ErasureWork {
        ready_at: "due".to_string(), attempts: 2, next_fence: 8,
        lease: Some(ErasureLease { holder: "holder".to_string(), fence: 7, token: "token".to_string(), expires_at: "old".to_string() }),
    };
    release_lease(&mut work, LeaseRelease::Defer { until: "later".to_string() });
    assert(work.lease.is_none() && work.attempts == 2 && work.next_fence == 8 && work.ready_at@ == "later"@); // checks release_lease_rule as release-lease with release_clears_only_authority_and_the_selected_schedule in lease_writes_keep_the_exact_work_fields
}

pub fn claim_writes_its_exact_authority_without_moving_the_schedule(token: String) {
    let mut work = ErasureWork { ready_at: "due".to_string(), attempts: 2, next_fence: 8, lease: None };
    let ghost expected = token@;
    install_lease(&mut work, ErasureLease {
        holder: "worker".to_string(), token, fence: 8, expires_at: "expiry".to_string(),
    }, 9);
    assert(work.next_fence == 9 && work.attempts == 2 && work.ready_at@ == "due"@ && work.lease.is_some() // checks install_lease_rule as install-lease with claim_writes_its_exact_authority_without_moving_the_schedule in lease_writes_keep_the_exact_work_fields
        && work.lease->Some_0.token@ == expected && work.lease->Some_0.fence == 8
        && work.lease->Some_0.expires_at@ == "expiry"@ && work.lease->Some_0.holder@ == "worker"@);
}

pub fn an_initial_claim_starts_at_fence_one_and_has_no_holder() {
    let work = first_work("new-boundary");
    assert(work.lease.is_none() && work.next_fence == 1 && work.attempts == 0 // checks first_work_rule as first-work with an_initial_claim_starts_at_fence_one_and_has_no_holder in lease_writes_keep_the_exact_work_fields
        && work.ready_at@ == "new-boundary"@);
}

pub fn receipt_clock_refuses_missing_or_overflowed_instants() {
    let exact = shift_receipt_time(Some(9), 3);
    let missing = shift_receipt_time(None, 3);
    let overflowed = shift_receipt_time(Some(u64::MAX), 1);
    let last = shift_receipt_time(Some(u64::MAX), 0);
    assert(exact == Some(12) && missing.is_none() && overflowed.is_none() && last == Some(u64::MAX)); // checks shifted_receipt_time_rule as shift-receipt-time with receipt_clock_refuses_missing_or_overflowed_instants in lease_writes_keep_the_exact_work_fields
}

pub fn zero_lease_cannot_claim_even_due_work() {
    let valid = claim_inputs_admitted(true, true, true);
    let missing_holder = claim_inputs_admitted(false, true, true);
    let zero_lease = claim_inputs_admitted(true, false, true);
    let pending = claim_inputs_admitted(true, true, false);
    assert(valid && !missing_holder && !zero_lease && !pending); // checks claim_input_rule as claim-input with zero_lease_cannot_claim_even_due_work in lease_writes_keep_the_exact_work_fields
}

pub fn a_request_gets_exactly_seven_days_after_its_own_observation() {
    let at_epoch = initial_request_deadline(Some(0));
    let invalid = initial_request_deadline(None);
    let near_max = initial_request_deadline(Some(u64::MAX - 604_800));
    let outside = initial_request_deadline(Some(u64::MAX - 604_799));
    assert(at_epoch == Some(604_800) && invalid.is_none() && near_max == Some(u64::MAX) // checks request_deadline_rule as request-deadline with a_request_gets_exactly_seven_days_after_its_own_observation in lease_writes_keep_the_exact_work_fields
        && outside.is_none());
}

pub fn a_terminal_history_entry_never_overwrites_prior_progress(first: u64, last: u64) {
    let mut history = vec![first, 2u64];
    append_completed_step(&mut history, last);
    assert(history@ =~= seq![first, 2u64, last]); // checks completed_history_rule as completed-history with a_terminal_history_entry_never_overwrites_prior_progress in completion_scrubs_each_personal_inventory_without_losing_aggregate_counts
}

pub fn lease_claim_cannot_reuse_the_last_fence_after_exhaustion() {
    let ready = next_claim_fence(u64::MAX - 1);
    let exhausted = next_claim_fence(u64::MAX);
    assert(ready == Some(u64::MAX) && exhausted.is_none()); // checks next_claim_fence_rule as next-claim-fence with lease_claim_cannot_reuse_the_last_fence_after_exhaustion in lease_writes_keep_the_exact_work_fields
}

pub fn event_sequence_is_zero_padded_ascii_decimal() {
    proof { reveal_with_fuel(event_decimal_power, 22); }
    let digits = event_sequence_decimal(17, 20);
    let zero = event_sequence_decimal(0, 1);
    assert(digits@.len() == 20 && event_decimal_value(digits@) == 17 // checks event_sequence_decimal_rule as event-sequence-decimal with event_sequence_is_zero_padded_ascii_decimal in event_receipt_uses_exact_key_schema_and_expiry
        && zero@.len() == 1 && event_decimal_value(zero@) == 0);
}

pub fn event_envelope_uses_its_receipt_identity_and_expiry(id: &str, expiry: &str) {
    let event = event_envelope(id, 99, 7, Some(expiry));
    let no_expiry = event_envelope("alternate", u64::MAX, 0, None);
    assert(event.deletion_id == id && event.separator@ == ":"@ && event.sequence@.len() == 20 // checks event_envelope_rule as event-envelope with event_envelope_uses_its_receipt_identity_and_expiry in event_receipt_uses_exact_key_schema_and_expiry
        && event_decimal_value(event.sequence@) == 99 && event.schema_version == 7 && event.expiry == Some(expiry)
        && no_expiry.expiry.is_none() && no_expiry.deletion_id@ == "alternate"@);
}

pub fn receipt_decode_releases_only_the_decoded_coherent_receipt(receipt: u64) {
    let malformed = plan_decoded_receipt::<u64>(None);
    let invalid = plan_decoded_receipt(Some((7u64, false)));
    let coherent = plan_decoded_receipt(Some((receipt, true)));
    assert(malformed == DecodedReceipt::Malformed && invalid == DecodedReceipt::InconsistentIdentity // checks receipt_decode_rule as receipt-decode with receipt_decode_releases_only_the_decoded_coherent_receipt in receipt_schema_and_replay_keys_refuse_in_order
        && coherent == DecodedReceipt::Read(receipt));
}

pub fn receipt_bson_keeps_its_owner_index_order_and_expiry(id: &str) {
    let keys = ["second".to_string(), "first".to_string(), "second".to_string()];
    let envelope = receipt_envelope(id, 17, &keys, Some("expiry"));
    assert(envelope.id@ == id@ && envelope.schema_version == 17 && envelope.request_keys@ == keys@ // checks receipt_envelope_rule as receipt-envelope with receipt_bson_keeps_its_owner_index_order_and_expiry in receipt_and_audit_rows_keep_the_existing_bson_keys
        && envelope.expiry == Some("expiry"));
}

pub fn active_lookup_requires_same_owner_and_latest_can_read_an_owned_tombstone() {
    let active = receipt_lookup_matches("owner", "owner", true, true);
    let tombstone = receipt_lookup_matches("owner", "owner", false, true);
    let owned_latest = receipt_lookup_matches("owner", "owner", false, false);
    let other_latest = receipt_lookup_matches("owner", "other", true, false);
    assert(active && !tombstone && owned_latest && !other_latest); // checks receipt_lookup_rule as receipt-lookup with active_lookup_requires_same_owner_and_latest_can_read_an_owned_tombstone in receipt_lookup_prefers_active_then_time_then_id
}

pub fn residue_names_include_undrained_keys_in_fixed_order() {
    proof { reveal_with_fuel(named_record_residue, 5); }
    let records = [("agents", 1u64), ("comments", 0u64), ("documents", 3u64)];
    let names = residue_class_names(&records, 2, 1, 0, false);
    let clear = residue_class_names(&[], 0, 0, 0, true);
    assert(names@ =~= seq!["agents", "documents", "objects", "homes", "keys"] && clear@.len() == 0); // checks residue_class_names_rule as residue-class-names with residue_names_include_undrained_keys_in_fixed_order in residue_holds_completion_on_every_nonempty_class_or_missing_key_time
}

pub fn an_ascii_event_digit_preserves_the_prefix_and_adds_one_place() {
    let mut digits = vec![47u8, 51u8];
    append_event_digit(&mut digits, 55);
    assert(digits@ =~= seq![47u8, 51u8, 55u8]); // checks event_digit_append_rule as event-digit-append with an_ascii_event_digit_preserves_the_prefix_and_adds_one_place in event_receipt_uses_exact_key_schema_and_expiry
}


pub fn stale_authority_is_refused_before_an_invalid_timestamp() {
    let stale = account_erasure_fence_admission(false, false);
    let missing = account_erasure_fence_admission(true, false);
    let live = account_erasure_fence_admission(true, true);
    assert(stale == ErasureFenceAdmission::Stale && missing == ErasureFenceAdmission::InvalidTime // checks erasure_fence_admission_rule as erasure-fence-admission with stale_authority_is_refused_before_an_invalid_timestamp in lease_writes_keep_the_exact_work_fields
        && live == ErasureFenceAdmission::Live);
}

pub fn only_completed_receipts_end_the_active_index() {
    let running = account_erasure_status_active(AccountDeletionStatus::Running);
    let blocked = account_erasure_status_active(AccountDeletionStatus::Blocked);
    let completed = account_erasure_status_active(AccountDeletionStatus::Completed);
    assert(running && blocked && !completed); // checks erasure_active_status_rule as erasure-active-status with only_completed_receipts_end_the_active_index in lease_writes_keep_the_exact_work_fields
}

pub fn only_blocked_receipts_can_rearm() {
    let running = account_erasure_can_rearm(AccountDeletionStatus::Running);
    let blocked = account_erasure_can_rearm(AccountDeletionStatus::Blocked);
    let completed = account_erasure_can_rearm(AccountDeletionStatus::Completed);
    assert(!running && blocked && !completed); // checks erasure_rearm_admission_rule as erasure-rearm-admission with only_blocked_receipts_can_rearm in lease_writes_keep_the_exact_work_fields
}

pub fn rearm_clears_the_reason_and_block_retains_the_new_reason(reason: u64) {
    let mut status = AccountDeletionStatus::Running;
    let mut block = None;
    let mut previously_blocked = AccountDeletionStatus::Blocked;
    let mut previous_reason = Some(19u64);
    apply_erasure_status_write(&mut status, &mut block, ErasureStatusWrite::Block(reason));
    apply_erasure_status_write(&mut previously_blocked, &mut previous_reason, ErasureStatusWrite::Rearm);
    assert(status == AccountDeletionStatus::Blocked && block == Some(reason) // checks erasure_status_write_rule as erasure-status-write with rearm_clears_the_reason_and_block_retains_the_new_reason in lease_writes_keep_the_exact_work_fields
        && previously_blocked == AccountDeletionStatus::Running && previous_reason.is_none());
}

pub fn the_terminal_write_keeps_history_and_publishes_completed_status(mut inventory: ErasureInventory) {
    let ghost counts = inventory.counts;
    let mut previous = vec![5u64];
    let mut status = AccountDeletionStatus::Running;
    let mut subject = Some(2u64);
    let mut active = Some("active".to_owned());
    let mut block = Some(3u64);
    let mut lease = Some(8u64);
    let mut completed = None;
    let mut expires = None;
    let mut recheck = None;
    write_erasure_tombstone(
        ErasureCompletionTimes { completed_at: "committed", expire_at: "expiry".to_owned(), reverify_at: "recheck".to_owned() },
        &mut inventory, &mut previous, 9u64, &mut status, &mut subject, &mut active, &mut block,
        &mut lease, &mut completed, &mut expires, &mut recheck,
    );
    assert(status == AccountDeletionStatus::Completed && inventory.counts == counts && previous@ =~= seq![5u64, 9u64]); // checks tombstone_frame_rule as tombstone-frame with the_terminal_write_keeps_history_and_publishes_completed_status in completion_scrubs_each_personal_inventory_without_losing_aggregate_counts
}

pub fn supplemental_debt_binds_the_exact_credential_target() {
    let good = supplemental_debt_envelope_valid(SupplementalDebtEnvelope {
        identity_fields: 3, generation: 4, captured_generation: Some(4), shard: 2,
        expected_shard: 2, fence: 8, resource_kind: Some("sandbox"), resource_id: Some("owned"),
        sandbox: "owned", kind: Some("revoke"), credential_kind: "revoke",
        null_source_guard: true, exact_target: true,
    });
    let bad = supplemental_debt_envelope_valid(SupplementalDebtEnvelope {
        identity_fields: 3, generation: 4, captured_generation: Some(4), shard: 2,
        expected_shard: 2, fence: 8, resource_kind: Some("sandbox"), resource_id: Some("owned"),
        sandbox: "owned", kind: Some("revoke"), credential_kind: "revoke",
        null_source_guard: true, exact_target: false,
    });
    assert(good && !bad); // checks supplemental_debt_envelope_rule as supplemental-debt-envelope with supplemental_debt_binds_the_exact_credential_target in retirement_qualification_requires_exact_retained_authority
}

pub fn both_supplement_identifiers_must_match_the_computed_one() {
    let valid = supplemental_debt_keys_valid(Some("expected"), Some("expected"), "expected");
    let foreign_id = supplemental_debt_keys_valid(Some("other"), Some("expected"), "expected");
    let absent_key = supplemental_debt_keys_valid(Some("expected"), None, "expected");
    assert(valid && !foreign_id && !absent_key); // checks supplemental_debt_keys_rule as supplemental-debt-keys with both_supplement_identifiers_must_match_the_computed_one in retirement_qualification_requires_exact_retained_authority
}

pub fn unconfirmed_supplement_never_consumes_its_due_key(key: u64) {
    let settled = plan_supplement_settlement(true, key);
    let overdue = plan_supplement_settlement(false, 8u64);
    assert(settled == SupplementSettlement::Consume(key) && overdue == SupplementSettlement::Reject); // checks supplement_settlement_rule as supplement-settlement with unconfirmed_supplement_never_consumes_its_due_key in retirement_qualification_requires_exact_retained_authority
}

pub fn the_erasure_stage_location_is_exact() {
    let first = erasure_step_position(ErasureStep::Inventory);
    let homes = erasure_step_position(ErasureStep::ReleaseHomes);
    let last = erasure_step_position(ErasureStep::VerifyNoResidue);
    assert(first == 0 && homes == 2 && last == 6); // checks erasure_position_rule as erasure-position with the_erasure_stage_location_is_exact in only_the_immediate_successor_can_advance
}

pub fn creation_requires_both_personal_identity_and_valid_receipt_id() {
    let valid = new_receipt_identity_allowed(true, true);
    let no_subject = new_receipt_identity_allowed(false, true);
    let malformed = new_receipt_identity_allowed(true, false);
    assert(valid && !no_subject && !malformed); // checks new_receipt_identity_rule as new-receipt-identity with creation_requires_both_personal_identity_and_valid_receipt_id in lease_writes_keep_the_exact_work_fields
}

pub fn a_new_receipt_starts_running_at_inventory_and_claim_fence_one() {
    let initial = initial_erasure_state("requested");
    assert(initial.status == AccountDeletionStatus::Running && initial.step == ErasureStep::Inventory // checks initial_erasure_state_rule as initial-erasure-state with a_new_receipt_starts_running_at_inventory_and_claim_fence_one in lease_writes_keep_the_exact_work_fields
        && initial.work.lease.is_none() && initial.work.next_fence == 1 && initial.work.attempts == 0
        && initial.work.ready_at@ == "requested"@ && initial.revision == 1 && initial.event_seq == 1);
}

pub fn a_provided_key_never_gains_managed_revocation_authority() {
    let managed = retirement_provider_key_allowed(true, true, false);
    let provided = retirement_provider_key_allowed(true, true, true);
    let malformed = retirement_provider_key_allowed(true, false, false);
    let foreign_material = retirement_provider_key_allowed(false, true, false);
    assert(managed && !provided && !malformed && !foreign_material); // checks retirement_provider_key_rule as retirement-provider-key with a_provided_key_never_gains_managed_revocation_authority in retirement_qualification_requires_exact_retained_authority
}

pub fn a_late_credential_route_keeps_or_matches_the_pinned_connection() {
    let absent = bind_retirement_credential_route(Some("pinned".to_owned()), None);
    let matching = bind_retirement_credential_route(Some("pinned".to_owned()), Some(("pinned".to_owned(), true)));
    let foreign = bind_retirement_credential_route(Some("pinned".to_owned()), Some(("foreign".to_owned(), true)));
    let invalid = bind_retirement_credential_route(None, Some(("foreign".to_owned(), false)));
    assert(absent.is_ok() && absent->Ok_0.is_some() && absent->Ok_0->Some_0@ == "pinned"@ // checks retirement_credential_route_rule as retirement-credential-route with a_late_credential_route_keeps_or_matches_the_pinned_connection in retirement_qualification_requires_exact_retained_authority
        && matching.is_ok() && matching->Ok_0.is_some() && matching->Ok_0->Some_0@ == "pinned"@
        && foreign.is_err() && invalid.is_err());
}

pub fn a_foreign_revocation_prevents_reusing_the_observed_late_key(key: u64) {
    let allowed = allow_retirement_late_key(key, false);
    let foreign = allow_retirement_late_key(9u64, true);
    assert(allowed == Some(key) && foreign.is_none()); // checks retirement_foreign_revocation_rule as retirement-foreign-revocation with a_foreign_revocation_prevents_reusing_the_observed_late_key in retirement_qualification_requires_exact_retained_authority
}

pub fn only_an_unknown_store_commit_requests_exact_readback() {
    let unknown = worker_store_error(AccountDeletionError::RecoveryRequired);
    let stale = worker_store_error(AccountDeletionError::StaleFence);
    let invalid = worker_store_error(AccountDeletionError::Invalid);
    assert(unknown == (AccountDeletionError::RecoveryRequired, false, true) // checks worker_store_error_rule as worker-store-error with only_an_unknown_store_commit_requests_exact_readback in worker_publication_requires_exact_commit_and_completion
        && stale == (AccountDeletionError::StaleFence, true, false)
        && invalid == (AccountDeletionError::Invalid, false, false));
}

pub fn renewal_distinguishes_local_stale_fence_commit_conflict_and_uncertainty() {
    let stale = worker_renewal_error(AccountDeletionError::StaleFence);
    let conflict = worker_renewal_error(AccountDeletionError::Conflict);
    let unknown = worker_renewal_error(AccountDeletionError::RecoveryRequired);
    assert(stale == (AccountDeletionError::StaleFence, true, false) // checks worker_renewal_error_rule as worker-renewal-error with renewal_distinguishes_local_stale_fence_commit_conflict_and_uncertainty in worker_renewal_classifies_store_conflict_without_accepting_it
        && conflict == (AccountDeletionError::Conflict, false, true)
        && unknown == (AccountDeletionError::RecoveryRequired, false, false));
}

pub fn erasure_errors_keep_their_exact_message_and_dynamic_detail() {
    let progress = account_deletion_error_message(&AccountDeletionError::InProgress);
    let failure = AccountDeletionError::Store("fixture error".to_owned());
    let stored = account_deletion_error_message(&failure);
    assert(progress.0@ == "account deletion is in progress"@ && progress.1.is_none() // checks deletion_error_message_rule as deletion-error-message with erasure_errors_keep_their_exact_message_and_dynamic_detail in worker_renewal_classifies_store_conflict_without_accepting_it
        && stored.0@ == "account deletion store unavailable: "@
        && stored.1.is_some() && stored.1->Some_0@ == "fixture error"@);
}

pub fn terminal_commit_validates_exact_evidence_and_time(progress: u64) {
    let absent = plan_receipt_write_evidence(true, None::<u64>, Some(9u64));
    let missing_at = plan_receipt_write_evidence(true, Some(8u64), None::<u64>);
    let exact = plan_receipt_write_evidence(true, Some(progress), Some(9u64));
    let ordinary = plan_receipt_write_evidence(false, Some(progress), Some(9u64));
    assert(absent == ReceiptWriteEvidence::InvalidCompletion && missing_at == ReceiptWriteEvidence::InvalidCompletion // checks receipt_write_evidence_rule as receipt-write-evidence with terminal_commit_validates_exact_evidence_and_time in durable_receipt_rejects_foreign_lease_and_event
        && exact == (ReceiptWriteEvidence::ValidateCompletion { checkpoint: progress, committed_at: 9u64 })
        && ordinary == ReceiptWriteEvidence::SaveProgress(progress));
}


pub fn completion_deadlines_bind_retention_and_exactly_one_day() {
    let exact = completion_deadlines(3, 9_000);
    let zero_seconds = completion_deadlines(3, 0);
    let expiry_overflow = completion_deadlines(3, u64::MAX);
    let recheck_overflow = completion_deadlines(u64::MAX - 86_399, 0);
    assert(exact == Some(CompletionDeadlines { expires_at: 9_003, reverify_at: 86_403 }) // checks completion_deadlines_rule as completion-deadlines with completion_deadlines_bind_retention_and_exactly_one_day in completion_scrubs_each_personal_inventory_without_losing_aggregate_counts
        && zero_seconds == Some(CompletionDeadlines { expires_at: 3, reverify_at: 86_403 })
        && expiry_overflow.is_none() && recheck_overflow.is_none());
}

pub fn completed_readback_checks_the_timestamp_even_with_a_checkpoint() {
    let no_time = plan_receipt_readback_evidence(true, Some(7u64), None::<u64>);
    let no_checkpoint = plan_receipt_readback_evidence(true, None::<u64>, Some(9u64));
    let valid = plan_receipt_readback_evidence(true, Some(7u64), Some(9u64));
    let progress = plan_receipt_readback_evidence(false, Some(3u64), None::<u64>);
    let ordinary = plan_receipt_readback_evidence(false, None::<u64>, None::<u64>);
    assert(no_time == ReceiptReadbackEvidence::MissingCompletionTime(7u64) // checks receipt_readback_evidence_rule as receipt-readback-evidence with completed_readback_checks_the_timestamp_even_with_a_checkpoint in durable_receipt_rejects_foreign_lease_and_event
        && no_checkpoint == ReceiptReadbackEvidence::MissingCheckpoint
        && valid == (ReceiptReadbackEvidence::Completed { checkpoint: 7u64, committed_at: 9u64 })
        && progress == ReceiptReadbackEvidence::Ordinary(Some(3u64))
        && ordinary == ReceiptReadbackEvidence::Ordinary(None));
}


pub fn a_claim_reserves_the_old_fence_and_next_audit_sequence() {
    let valid = reserve_erasure_claim(5, 2, 3, true);
    let expired = reserve_erasure_claim(5, 2, 3, false);
    let overflow = reserve_erasure_claim(5, 2, u64::MAX, true);
    assert(valid.is_some() && valid->Some_0.fence == 5 && valid->Some_0.next_fence == 6 // checks claim_reservation_rule as erasure-claim-reservation with a_claim_reserves_the_old_fence_and_next_audit_sequence in erasure_transitions_write_exact_audits_and_refuse_atomically
        && valid->Some_0.revision == 3 && valid->Some_0.sequence == 4
        && expired.is_none() && overflow.is_none());
}

pub fn a_defer_moves_revision_without_an_audit_event() {
    let mut work = first_work("before");
    let mut revision = 3;
    let mut sequence = 7;
    let success = apply_silent_erasure_change(&mut work, &mut revision, &mut sequence,
        SilentErasureChange::Defer { until: "later".to_owned() });
    let refused = apply_silent_erasure_change(&mut work, &mut revision, &mut sequence,
        SilentErasureChange::Renew { expires_at: "future".to_owned(), expiry_is_later: true });
    assert(success && !refused && revision == 4 && sequence == 7 // checks silent_erasure_change_rule as erasure-silent-change with a_defer_moves_revision_without_an_audit_event in erasure_transitions_write_exact_audits_and_refuse_atomically
        && work.ready_at@ == "later"@ && work.attempts == 0 && work.lease.is_none());
}

pub fn advance_records_inventory_before_scheduling_retirement() {
    let mut work = first_work("before");
    let mut step = ErasureStep::Inventory;
    let mut revision = 3;
    let mut sequence = 8;
    let mut history = Vec::new();
    let completed = advance_erasure_work(&mut step, &mut work, &mut revision, &mut sequence, &mut history, "at", 4u64, 7u64);
    let mut refused_step = ErasureStep::VerifyNoResidue;
    let refused = advance_erasure_work(&mut refused_step, &mut work, &mut revision, &mut sequence, &mut history, "other", 5u64, 6u64);
    assert(completed.is_some() && history@.len() == 1 && history@[0].step == ErasureStep::Inventory // checks erasure_advance_frame as erasure-advance-frame with advance_records_inventory_before_scheduling_retirement in erasure_transitions_write_exact_audits_and_refuse_atomically
        && history@[0].completed_at@ == "at"@ && history@[0].counts == 4
        && completed->Some_0.step == ErasureStep::Inventory && completed->Some_0.kind == (ErasureEventKind::Completed { counts: 7u64 })
        && completed->Some_0.sequence == 9 && step == ErasureStep::RetireSandboxes
        && refused.is_none() && refused_step == ErasureStep::VerifyNoResidue
        && revision == 4 && sequence == 9 && work.ready_at@ == "at"@);
}

pub fn retry_keeps_its_failure_and_current_step() {
    let mut work = first_work("before");
    let mut revision = 3;
    let mut sequence = 8;
    let retry = retry_erasure_work::<()>(&mut work, &mut revision, &mut sequence,
        ErasureStep::EraseRecords, "later".to_owned(), ErasureFailureCode::RateLimited);
    let mut saturated = u64::MAX;
    let refused = retry_erasure_work::<()>(&mut work, &mut saturated, &mut sequence,
        ErasureStep::EraseRecords, "other".to_owned(), ErasureFailureCode::Unavailable);
    assert(retry.is_some() && retry->Some_0.kind == (ErasureEventKind::Retried { failure: ErasureFailureCode::RateLimited }) // checks erasure_retry_frame as erasure-retry-frame with retry_keeps_its_failure_and_current_step in erasure_transitions_write_exact_audits_and_refuse_atomically
        && retry->Some_0.step == ErasureStep::EraseRecords && retry->Some_0.sequence == 9
        && work.ready_at@ == "later"@ && work.attempts == 1 && revision == 4 && sequence == 9
        && refused.is_none());
}

pub fn block_preserves_private_reason_and_audits_only_the_supplied_reason() {
    let mut work = first_work("before");
    let mut status = AccountDeletionStatus::Running;
    let mut block = None;
    let mut revision = 3;
    let mut sequence = 8;
    let refused = change_erasure_status::<()>(&mut status, &mut block, &mut work, &mut revision, &mut sequence,
        ErasureStep::Inventory, ErasureStatusChange::Rearm { at: "at".to_owned() });
    let event = change_erasure_status::<()>(&mut status, &mut block, &mut work, &mut revision, &mut sequence,
        ErasureStep::Inventory, ErasureStatusChange::Block {
            reason: ErasureBlock::OwnerAuthorityUnavailable,
            audit_reason: ErasureBlock::BillingSettlementPending,
        });
    assert(event.is_some() && event->Some_0.kind == (ErasureEventKind::Blocked { reason: ErasureBlock::BillingSettlementPending }) // checks erasure_status_frame as erasure-status-frame with block_preserves_private_reason_and_audits_only_the_supplied_reason in erasure_transitions_write_exact_audits_and_refuse_atomically
        && event->Some_0.step == ErasureStep::Inventory && event->Some_0.sequence == 9
        && refused.is_none() && status == AccountDeletionStatus::Blocked
        && block == Some(ErasureBlock::OwnerAuthorityUnavailable)
        && work.ready_at@ == "before"@ && revision == 4 && sequence == 9);
}


pub fn the_initial_identity_keeps_both_digest_fields() {
    let identity = erasure_request_identity(7u64, 19u64, "digest".to_owned());
    assert(identity.id == 7 && identity.subject == Some(19u64) // checks request_identity_frame as erasure-request-identity with the_initial_identity_keeps_both_digest_fields in erasure_transitions_write_exact_audits_and_refuse_atomically
        && identity.subject_hash@ == "digest"@ && identity.active_subject_hash.is_some()
        && identity.active_subject_hash->Some_0@ == "digest"@);
}

pub fn the_start_audit_carries_the_current_step_and_sequence() {
    let audit = erasure_started_audit::<()>(ErasureStep::RetireSandboxes, 9);
    assert(audit.sequence == 9 && audit.step == ErasureStep::RetireSandboxes // checks erasure_started_audit_frame as erasure-started-audit with the_start_audit_carries_the_current_step_and_sequence in erasure_transitions_write_exact_audits_and_refuse_atomically
        && audit.kind == ErasureEventKind::Started);
}

}
