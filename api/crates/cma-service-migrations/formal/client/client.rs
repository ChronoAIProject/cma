use cma_service_migrations::{
    accepts_completion_link, accepts_readonly_get_parameter_privilege, check_release_identity,
    completed_attempt_rule, completion_link_rule, is_lower_hex, lower_hex_rule,
    matches_completed_attempt, matches_receipt_identity, readonly_get_parameter_rule,
    receipt_identity_rule, release_identity_rule, plan_claim, ClaimStep,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

#[path = "capture_client.rs"]
mod capture;
#[path = "capture_custody_client.rs"]
mod custody;
#[path = "capture_validation_client.rs"]
mod validation;
#[path = "convergence_client.rs"]
mod convergence;
#[path = "ledger_client.rs"]
mod ledger;
#[path = "schema_client.rs"]
mod schema;

verus! {

pub fn check_claim_observations() {
    use cma_service_migrations::{check_claim_observation, ClaimObservation};
    let ready = check_claim_observation(ClaimObservation::PrerequisiteCompleted(true));
    let incomplete = check_claim_observation(ClaimObservation::PrerequisiteCompleted(false));
    let known = check_claim_observation(ClaimObservation::UnknownHistoryPresent(false));
    let unknown = check_claim_observation(ClaimObservation::UnknownHistoryPresent(true));
    assert(ready == Ok(()) && incomplete == Err("migration prerequisite is incomplete") && known == Ok(()) && unknown == Err("unknown migration history or checksum; older migrator refused")); // checks claim_observation_rule as claim-observation with check_claim_observations in migration_followup_requires_a_completion_receipt
}

pub fn check_claim_readback() {
    use cma_service_migrations::claim_readback;
    let exact = claim_readback(Some(3), Some(7u32));
    let no_fence = claim_readback(None, None::<u32>);
    let no_clock = claim_readback(Some(3), None::<u32>);
    assert(exact == Ok((3, 7u32)) && no_fence == Err("invalid migration fence") && no_clock == Err("invalid migration clock")); // checks claim_readback_rule as claim-readback with check_claim_readback in migration_followup_requires_a_completion_receipt
}

pub fn check_prepared_followup() {
    use cma_service_migrations::observes_prepared_followup;
    let reuse = observes_prepared_followup(true, true, Some(false));
    let active = observes_prepared_followup(true, false, Some(false));
    let pending = observes_prepared_followup(true, true, Some(true));
    let missing = observes_prepared_followup(true, true, None);
    let drift = observes_prepared_followup(false, true, Some(false));
    assert(reuse && !active && !pending && !missing && !drift); // checks prepared_followup_rule as prepared-followup with check_prepared_followup in migration_followup_requires_a_completion_receipt
}

pub fn check_idle_observation() {
    use cma_service_migrations::idle_observation;
    let quiet = idle_observation(true, Some(false));
    let active = idle_observation(true, Some(true));
    let absent = idle_observation(true, None);
    let refused = idle_observation(false, Some(false));
    assert(quiet && !active && !absent && !refused); // checks idle_observation_rule as idle-observation with check_idle_observation in migration_followup_requires_a_completion_receipt
}


pub fn validate_release_uses_the_final_repository_segment(release: &cma_service_migrations::Release, service: &str) {
    let returned = release.validate(service);
    let ghost expected = cma_service_migrations::release_bytes_result(
        release.source.spec_bytes(), release.image.spec_bytes(), service.spec_bytes(),
    );
    assert(returned == expected); // checks release_validate_rule as release-validate with validate_release_uses_the_final_repository_segment in release_validate_boundaries
}

pub fn check_release_bytes_refuses_empty_source(image: &[u8], service: &[u8]) {
    let returned = cma_service_migrations::validate_release_bytes(&[], image, service);
    assert(returned == Err("migration requires the service's immutable release identity")); // checks release_bytes_result as release-nested-service with check_release_bytes_refuses_empty_source in release_validate_boundaries
}

pub fn check_effect_outcome() {
    use cma_service_migrations::{effect_outcome, EffectReply};
    let uncertain = effect_outcome(EffectReply::DriverError {
        server_refusal: true, unknown_commit: true, retryable_write: false,
    });
    assert(uncertain.is_none()); // checks effect_outcome_rule as effect-outcome with check_effect_outcome in tests::startup_refuses_own_unresolved_final_marker_and_observes_only_fenced_completion
    let definite = effect_outcome(EffectReply::DriverError {
        server_refusal: true, unknown_commit: false, retryable_write: false,
    });
    assert(definite == Some("server_refused"));
}

pub fn check_shared_resource() {
    let accepted = cma_service_migrations::accepts_shared_resource(2, Some("own"), "own");
    let foreign = cma_service_migrations::accepts_shared_resource(2, Some("other"), "own");
    let extra = cma_service_migrations::accepts_shared_resource(3, Some("own"), "own");
    assert(accepted && !foreign && !extra); // checks shared_resource_rule as shared-resource with check_shared_resource in mongodb_authority_boundaries
}

pub fn check_single_authenticated_user() {
    let absent = cma_service_migrations::one_authenticated_user(0);
    let exact = cma_service_migrations::one_authenticated_user(1);
    let multiple = cma_service_migrations::one_authenticated_user(2);
    assert(!absent && exact && !multiple); // checks one_authenticated_user_rule as one-authenticated-user with check_single_authenticated_user in mongodb_authority_boundaries
}

pub fn check_required_action_coverage() {
    let grants: &[(&str, &str)] = &[("", "find"), ("ledger", "insert")];
    proof {
        reveal_strlit("");
        reveal_strlit("find");
        reveal_strlit("ledger");
        reveal_strlit("insert");
        reveal_strlit("other");
        assert(grants@ =~= seq![("", "find"), ("ledger", "insert")]);
        assert(cma_service_migrations::grant_covers(grants@[0], "ledger", "find"));
        assert forall |i: int| 0 <= i < grants@.len()
            implies !cma_service_migrations::grant_covers(#[trigger] grants@[i], "other", "insert") by {};
    }
    let wide = cma_service_migrations::covers_required_action(grants, "ledger", "find");
    let wrong = cma_service_migrations::covers_required_action(grants, "other", "insert");
    assert(wide && !wrong); // checks required_action_rule as required-action with check_required_action_coverage in mongodb_authority_boundaries
}

pub fn check_manifest_checksum() {
    let accepted = cma_service_migrations::validate_manifest_checksum("same", "same");
    let drift = cma_service_migrations::validate_manifest_checksum("registered", "different");
    assert(accepted == Ok(()) && drift == Err("manifest definition drift")); // checks manifest_checksum_rule as manifest-checksum with check_manifest_checksum in tests::dry_run_partial_ddl_rerun_and_drift
}

pub fn check_reviewed_drain_evidence(evidence: &str) {
    let result = cma_service_migrations::validate_evidence(evidence);
    let ghost blank = forall |i: int| 0 <= i < evidence@.len() ==> (#[trigger] evidence@[i]).is_whitespace();
    let ghost expected = if blank || evidence.spec_bytes().len() > 2048 {
        Err("a bounded reviewed drain evidence reference is required")
    } else { Ok(()) };
    assert(result == expected); // checks drain_evidence_rule as drain-evidence with check_reviewed_drain_evidence in migration_followup_requires_a_completion_receipt
}

pub fn check_receipt_identity() {
    let accepted = matches_receipt_identity(true, true, true, true);
    assert(accepted); // checks receipt_identity_rule as receipt-identity with check_receipt_identity in completion_link_boundaries
    let wrong_schema = matches_receipt_identity(false, true, true, true);
    let wrong_service = matches_receipt_identity(true, false, true, true);
    let wrong_migration = matches_receipt_identity(true, true, false, true);
    let wrong_checksum = matches_receipt_identity(true, true, true, false);
    assert(!wrong_schema && !wrong_service && !wrong_migration && !wrong_checksum);
}

proof fn receipt_identity_boundary() {
    assert(receipt_identity_rule(true, true, true, true, true));
    assert(!receipt_identity_rule(true, true, true, true, false));
    assert(receipt_identity_rule(false, true, true, true, false));
    assert(!receipt_identity_rule(false, true, true, true, true));
    assert(receipt_identity_rule(true, false, true, true, false));
    assert(receipt_identity_rule(true, true, false, true, false));
    assert(receipt_identity_rule(true, true, true, false, false));
}

pub fn check_completion_link() {
    let accepted = accepts_completion_link(true, true, true, 1);
    assert(accepted); // checks completion_link_rule as completion-link with check_completion_link in completion_link_boundaries
    let zero = accepts_completion_link(true, true, true, 0);
    let negative = accepts_completion_link(true, true, true, -1);
    let no_attempt = accepts_completion_link(true, true, false, 1);
    let wrong_kind = accepts_completion_link(true, false, true, 1);
    let wrong_identity = accepts_completion_link(false, true, true, 1);
    assert(!zero && !negative && !no_attempt && !wrong_kind && !wrong_identity);
}

proof fn completion_fence_boundary() {
    assert(completion_link_rule(true, true, true, 1, true));
    assert(!completion_link_rule(true, true, true, 1, false));
    assert(completion_link_rule(true, true, true, 0, false));
    assert(!completion_link_rule(true, true, true, 0, true));
}

pub fn check_completed_attempt() {
    let accepted = matches_completed_attempt(true, true, true, true, Some(0), 0);
    assert(accepted); // checks completed_attempt_rule as completed-attempt with check_completed_attempt in completed_attempt_boundaries
    let negative = matches_completed_attempt(true, true, true, true, Some(-1), -1);
    let missing_fence = matches_completed_attempt(true, true, true, true, None, 0);
    let wrong_fence = matches_completed_attempt(true, true, true, true, Some(1), 0);
    let wrong_id = matches_completed_attempt(true, false, true, true, Some(0), 0);
    let wrong_kind = matches_completed_attempt(true, true, false, true, Some(0), 0);
    let wrong_outcome = matches_completed_attempt(true, true, true, false, Some(0), 0);
    let wrong_identity = matches_completed_attempt(false, true, true, true, Some(0), 0);
    assert(negative);
    assert(!missing_fence && !wrong_fence && !wrong_id && !wrong_kind && !wrong_outcome && !wrong_identity);
}

proof fn exact_attempt_link_boundary() {
    assert(completed_attempt_rule(true, true, true, true, Some(0), 0, true));
    assert(!completed_attempt_rule(true, true, true, true, Some(0), 0, false));
    assert(completed_attempt_rule(true, true, true, true, Some(1), 0, false));
    assert(!completed_attempt_rule(true, true, true, true, None, 0, true));
}

pub fn check_lower_hex() {
    let valid_40 = is_lower_hex(&[b'0'; 40], 40);
    assert(valid_40); // checks lower_hex_rule as lower-hex with check_lower_hex in release_validate_boundaries
    let valid_64 = is_lower_hex(&[b'f'; 64], 64);
    let digits_and_hex = is_lower_hex(&[b'0', b'9', b'a', b'f'], 4);
    let short_40 = is_lower_hex(&[b'0'; 39], 40);
    let long_40 = is_lower_hex(&[b'0'; 41], 40);
    let below_zero: &[u8] = &[b'/'];
    let above_nine: &[u8] = &[b':'];
    let upper_a: &[u8] = &[b'A'];
    let below_a: &[u8] = &[b'`'];
    let above_f: &[u8] = &[b'g'];
    assert(below_zero@[0] == b'/');
    assert(above_nine@[0] == b':');
    assert(upper_a@[0] == b'A');
    assert(below_a@[0] == b'`');
    assert(above_f@[0] == b'g');
    let bad_zero = is_lower_hex(below_zero, 1);
    let bad_nine = is_lower_hex(above_nine, 1);
    let bad_upper = is_lower_hex(upper_a, 1);
    let bad_a = is_lower_hex(below_a, 1);
    let bad_f = is_lower_hex(above_f, 1);
    assert(valid_64 && digits_and_hex);
    assert(!short_40 && !long_40 && !bad_zero && !bad_nine && !bad_upper && !bad_a && !bad_f);
}

proof fn lower_hex_boundaries() {
    let digits = Seq::new(40, |_index: int| b'0');
    let hex = Seq::new(64, |_index: int| b'f');
    assert(lower_hex_rule(digits, 40, true));
    assert(!lower_hex_rule(digits, 40, false));
    assert(lower_hex_rule(digits.drop_last(), 40, false));
    assert(lower_hex_rule(digits.push(b'0'), 40, false));
    assert(lower_hex_rule(hex, 64, true));
    assert(lower_hex_rule(hex.update(63, b'9'), 64, true));
    assert(lower_hex_rule(hex.update(63, b'a'), 64, true));
    let bad_slash = hex.update(63, b'/');
    let bad_colon = hex.update(63, b':');
    let bad_upper = hex.update(63, b'A');
    let bad_backtick = hex.update(63, b'`');
    let bad_g = hex.update(63, b'g');
    assert(bad_slash[63] == b'/');
    assert(bad_colon[63] == b':');
    assert(bad_upper[63] == b'A');
    assert(bad_backtick[63] == b'`');
    assert(bad_g[63] == b'g');
    assert(lower_hex_rule(bad_slash, 64, false));
    assert(lower_hex_rule(bad_colon, 64, false));
    assert(lower_hex_rule(bad_upper, 64, false));
    assert(lower_hex_rule(bad_backtick, 64, false));
    assert(lower_hex_rule(bad_g, 64, false));
}

pub fn check_release_identity_client() {
    let accepted = check_release_identity(&[b'0'; 40], true, Some(&[b'a'; 64]));
    assert(accepted == Ok(())); // checks release_identity_rule as release-identity with check_release_identity_client in release_validate_boundaries
    let wrong_service = check_release_identity(&[b'0'; 40], false, Some(&[b'a'; 64]));
    let missing_digest = check_release_identity(&[b'0'; 40], true, None);
    let short_source = check_release_identity(&[b'0'; 39], true, Some(&[b'a'; 64]));
    let long_source = check_release_identity(&[b'0'; 41], true, Some(&[b'a'; 64]));
    let short_digest = check_release_identity(&[b'0'; 40], true, Some(&[b'a'; 63]));
    let long_digest = check_release_identity(&[b'0'; 40], true, Some(&[b'a'; 65]));
    let upper_source: &[u8] = &[b'A'; 40];
    let upper_digest: Option<&[u8]> = Some(&[b'A'; 64]);
    assert(upper_source@[0] == b'A');
    assert(upper_digest->Some_0@[0] == b'A');
    let bad_source_case = check_release_identity(upper_source, true, Some(&[b'a'; 64]));
    let bad_digest_case = check_release_identity(&[b'0'; 40], true, upper_digest);
    let ghost refused: Result<(), &'static str> =
        Err("migration requires the service's immutable release identity");
    assert(wrong_service == refused);
    assert(missing_digest == refused);
    assert(short_source == refused);
    assert(long_source == refused);
    assert(short_digest == refused);
    assert(long_digest == refused);
    assert(bad_source_case == refused);
    assert(bad_digest_case == refused);
}

proof fn release_identity_boundaries(digest: &[u8], short_digest: &[u8], long_digest: &[u8])
    requires
        lower_hex_rule(digest@, 64, true),
        short_digest@.len() == 63,
        long_digest@.len() == 65,
{
    let source = Seq::new(40, |_index: int| b'0');
    let refused: Result<(), &'static str> =
        Err("migration requires the service's immutable release identity");
    assert(release_identity_rule(source, true, Some(digest), Ok(())));
    assert(!release_identity_rule(source, true, Some(digest), refused));
    assert(release_identity_rule(source, false, Some(digest), refused));
    assert(!release_identity_rule(source, false, Some(digest), Ok(())));
    assert(release_identity_rule(source, true, None, refused));
    assert(!release_identity_rule(source, true, None, Ok(())));
    assert(release_identity_rule(source, true, Some(short_digest), refused));
    assert(!release_identity_rule(source, true, Some(short_digest), Ok(())));
    assert(release_identity_rule(source, true, Some(long_digest), refused));
    assert(!release_identity_rule(source, true, Some(long_digest), Ok(())));
    assert(release_identity_rule(source.drop_last(), true, Some(digest), refused));
    assert(!release_identity_rule(source.drop_last(), true, Some(digest), Ok(())));
    assert(release_identity_rule(source.push(b'0'), true, Some(digest), refused));
    assert(!release_identity_rule(source.push(b'0'), true, Some(digest), Ok(())));
}

pub fn check_readonly_get_parameter() {
    let accepted = accepts_readonly_get_parameter_privilege(2, 1, true, 1, true);
    assert(accepted); // checks readonly_get_parameter_rule as readonly-get-parameter with check_readonly_get_parameter in mongodb_authority_boundaries
    let extra_grant_field = accepts_readonly_get_parameter_privilege(3, 1, true, 1, true);
    let extra_resource_field = accepts_readonly_get_parameter_privilege(2, 2, true, 1, true);
    let not_cluster = accepts_readonly_get_parameter_privilege(2, 1, false, 1, true);
    let empty_actions = accepts_readonly_get_parameter_privilege(2, 1, true, 0, false);
    let extra_action = accepts_readonly_get_parameter_privilege(2, 1, true, 2, true);
    let wrong_action = accepts_readonly_get_parameter_privilege(2, 1, true, 1, false);
    assert(
        !extra_grant_field
            && !extra_resource_field
            && !not_cluster
            && !empty_actions
            && !extra_action
            && !wrong_action
    );
}

proof fn readonly_get_parameter_boundary() {
    assert(readonly_get_parameter_rule(2, 1, true, 1, true, true));
    assert(!readonly_get_parameter_rule(2, 1, true, 1, true, false));
    assert(readonly_get_parameter_rule(3, 1, true, 1, true, false));
    assert(readonly_get_parameter_rule(2, 2, true, 1, true, false));
    assert(readonly_get_parameter_rule(2, 1, false, 1, true, false));
    assert(readonly_get_parameter_rule(2, 1, true, 0, false, false));
    assert(readonly_get_parameter_rule(2, 1, true, 2, true, false));
    assert(!readonly_get_parameter_rule(2, 1, true, 2, true, true));
    assert(readonly_get_parameter_rule(2, 1, true, 1, false, false));
}

}

verus! {

pub fn check_claim_order() {
    let initial = cma_service_migrations::check_completion_for_claim(false, false);
    let followup = cma_service_migrations::check_completion_for_claim(true, true);
    let duplicate = cma_service_migrations::check_completion_for_claim(true, false);
    let premature = cma_service_migrations::check_completion_for_claim(false, true);
    assert(duplicate == Err("migration already completed; rerun status")); // checks claim_order_rule as claim-order with check_claim_order in migration_followup_requires_a_completion_receipt
    assert(premature == Err("migration completion is required before follow-up preparation"));
    assert(initial == Ok(()) && followup == Ok(()));
}

pub fn check_claim_plan() {
    let prerequisites: &[&str] = &["first", "second"];
    let strict = plan_claim(prerequisites, false, false);
    assert(strict.prerequisites@ == seq!["first", "second"]); // checks claim_plan_rule as claim-plan with check_claim_plan in migration_followup_requires_a_completion_receipt
    assert(strict.steps@ == seq![ClaimStep::CheckHistory, ClaimStep::CheckCompletion(false),
        ClaimStep::AcquireLease(true), ClaimStep::InterruptOlderAttempts, ClaimStep::InsertAttempt { legacy: false }]);
    let followup = plan_claim(prerequisites, false, true);
    assert(followup.steps@ == strict.steps@.update(1, ClaimStep::CheckCompletion(true)));
    let legacy = plan_claim(prerequisites, true, false);
    assert(legacy.prerequisites@.len() == 0);
    assert(legacy.steps@ == seq![ClaimStep::CheckHistory, ClaimStep::AcquireLease(false),
        ClaimStep::InterruptOlderAttempts, ClaimStep::InsertAttempt { legacy: true }]);
}

}

verus! {

pub fn check_marker_versions() {
    let strict = cma_service_migrations::check_marker_version(Some((true, None, Some(2))), true, &[1, 2], 2);
    assert(strict == Err("migration marker malformed")); // checks marker_version_rule as marker-version with check_marker_versions in migration_marker_checks_typed_versions
    let absent = cma_service_migrations::check_marker_version(None, true, &[], 2);
    let predecessor = cma_service_migrations::check_marker_version(Some((true, None, Some(1))), false, &[1, 2], 2);
    let current = cma_service_migrations::check_marker_version(Some((true, Some(2), None)), true, &[1, 2], 2);
    let field_drift = cma_service_migrations::check_marker_version(Some((false, None, None)), true, &[1, 2], 2);
    let unrecognized = cma_service_migrations::check_marker_version(Some((true, Some(3), None)), true, &[1, 2], 2);
    assert(absent == Ok(false) && predecessor == Ok(false) && current == Ok(true));
    assert(field_drift == Err("migration marker fields malformed"));
    assert(unrecognized == Err("unsupported prior schema version"));
}

}

verus! {

pub fn check_completion_observer() {
    let equal = cma_service_migrations::observes_completed_lease(Some(3), 3,
        cma_service_migrations::CompletionLock::Active {
            different_manifest: true, checksum_matches: true, has_holder: true,
        });
    assert(!equal); // checks completion_observer_rule as completion-observer with check_completion_observer in legacy_observer_requires_a_consistent_completion_fence
    let later = cma_service_migrations::observes_completed_lease(Some(4), 3,
        cma_service_migrations::CompletionLock::Active {
            different_manifest: true, checksum_matches: true, has_holder: true,
        });
    let idle = cma_service_migrations::observes_completed_lease(Some(3), 3,
        cma_service_migrations::CompletionLock::Idle {
            holder_empty: true, no_pending_effect: true,
        });
    let invalid = cma_service_migrations::observes_completed_lease(Some(4), 3,
        cma_service_migrations::CompletionLock::Invalid);
    assert(later && idle && !invalid);
}

}
