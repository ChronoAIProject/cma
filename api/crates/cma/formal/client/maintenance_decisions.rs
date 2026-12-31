//! Independent assertions for startup eligibility and maintenance readback.
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use maintenance_producer::maintenance_rules::{issuer_http_refusal, maintenance_preparation_result, PreparationOutcome};
use maintenance_producer::settings_rules::retained_attachment_choice;
use maintenance_producer::startup_rules::startup_receiver_candidate;
use vstd::prelude::*;
use maintenance_producer::wake_revision_rules::{stored_wake_revision, WakeRevisionField};

verus! {
fn check_startup_receiver_candidate(sandbox: bool, phase: OpExecPhase, kind: MajorOpKind) {
    let eligible = startup_receiver_candidate(Some((sandbox, phase, kind)));
    assert(eligible ==> sandbox && phase is Executing);
    let active = startup_receiver_candidate(None);
    let provision = startup_receiver_candidate(Some((true, OpExecPhase::Executing, MajorOpKind::ProvisionSandbox)));
    let claim = startup_receiver_candidate(Some((true, OpExecPhase::Executing, MajorOpKind::ClaimPreparedSandbox)));
    let revive = startup_receiver_candidate(Some((true, OpExecPhase::Executing, MajorOpKind::ReviveSandbox)));
    let rollback = startup_receiver_candidate(Some((true, OpExecPhase::FencingRollback, MajorOpKind::ReviveSandbox)));
    let agent = startup_receiver_candidate(Some((false, OpExecPhase::Executing, MajorOpKind::ReviveSandbox)));
    let restart = startup_receiver_candidate(Some((true, OpExecPhase::Executing, MajorOpKind::RestartAgent)));
    assert(!active && provision && claim && revive && !rollback && !agent && !restart); // checks startup_receiver_candidate_rule with check_startup_receiver_candidate in agent_manager::takeover::tests::only_executing_sandbox_operations_request_startup_receivers
}

fn check_retained_attachment_choice<P, M, E>(profile_permission: P, saved_permission: P, model: M, effort: E, pending: bool) {
    let actual = retained_attachment_choice(profile_permission, Some((saved_permission, model, effort)), pending);
    assert(actual.0 == saved_permission && (pending ==> actual.1 is None));
    let absent: (u8, Option<(u8, u8)>) = retained_attachment_choice(3u8, None, false);
    let waiting = retained_attachment_choice(3u8, Some((4u8, 12u8, 21u8)), true);
    let settled = retained_attachment_choice(3u8, Some((4u8, 12u8, 21u8)), false);
    assert(absent == (3u8, None) && waiting == (4u8, None) && settled == (4u8, Some((12u8, 21u8)))); // checks retained_attachment_choice_rule with check_retained_attachment_choice in sandbox::agent_worker::startup_support::settings_rules::tests::retained_choices_use_the_saved_permission_but_only_confirmed_model_and_effort
}

fn check_issuer_http_refusal(status: u16, maintenance: bool) {
    let actual = issuer_http_refusal(status, maintenance);
    assert(actual is ApprovalRequired ==> maintenance && (status == 401 || status == 403));
    let unauthorized = issuer_http_refusal(401, true);
    let forbidden = issuer_http_refusal(403, true);
    let ordinary = issuer_http_refusal(403, false);
    let throttle = issuer_http_refusal(429, true);
    let adjacent = issuer_http_refusal(428, true);
    let client = issuer_http_refusal(499, true);
    let server = issuer_http_refusal(500, true);
    let extension = issuer_http_refusal(u16::MAX, false);
    assert(unauthorized is ApprovalRequired && forbidden is ApprovalRequired && ordinary is Security && throttle is Unavailable && adjacent is Security && client is Security && server is Unavailable && extension is Unavailable); // checks issuer_http_refusal_rule with check_issuer_http_refusal in sandbox::credential::tests::provider_http_refusal_keeps_renewal_specific_approval_and_retry_boundaries
}

fn check_maintenance_preparation_result<T, E>(value: T, error: E, unavailable: E, fallback: E) {
    let success = maintenance_preparation_result(PreparationOutcome::Completed(Ok(value)), unavailable);
    let failure: Result<T, E> = maintenance_preparation_result(PreparationOutcome::Completed(Err(error)), fallback);
    assert(success == Ok(value));
    let elapsed: Result<u8, u8> = maintenance_preparation_result(PreparationOutcome::Elapsed, 7u8);
    let dependency: Result<u8, u8> = maintenance_preparation_result(PreparationOutcome::DependencyUnavailable, 7u8);
    let denied: Result<u8, u8> = maintenance_preparation_result(PreparationOutcome::Completed(Err(5u8)), 7u8);
    assert(failure == Err(error) && elapsed == Err(7u8) && dependency == Err(7u8) && denied == Err(5u8)); // checks maintenance_preparation_result_rule with check_maintenance_preparation_result in sandbox::credential::tests::maintenance_preparation_maps_timeout_and_unavailability_and_preserves_other_results
}

fn check_stored_wake_revision(observed: i64) {
    let signed = stored_wake_revision(WakeRevisionField::Signed(observed));
    assert(observed < 0 ==> signed is None);
    let missing = stored_wake_revision(WakeRevisionField::Missing);
    let wrong_type = stored_wake_revision(WakeRevisionField::WrongType);
    let negative = stored_wake_revision(WakeRevisionField::Signed(-1));
    let zero = stored_wake_revision(WakeRevisionField::Signed(0));
    let high = stored_wake_revision(WakeRevisionField::Signed(i64::MAX));
    assert(missing == Some(0) && wrong_type is None && negative is None && zero == Some(0) && high == Some(i64::MAX)); // checks stored_wake_revision_rule with check_stored_wake_revision in store::work_schema::credential_maintenance::renewal::tests::wake_revision_preserves_the_bson_type_and_nonnegative_boundary
}
}
