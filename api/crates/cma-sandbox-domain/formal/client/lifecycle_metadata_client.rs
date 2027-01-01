use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, LeaseObservation, MajorOpKind};
use cma_sandbox_domain::lifecycle_metadata::rules::{
    check_numbered_lifecycle, clear_cancelled_operation, failed_update_is_invalid, lifecycle_authority_is_invalid, lifecycle_control, lifecycle_has_control,
    home_recovery_context_is_invalid, lifecycle_numbered_lease, lifecycle_requires_numbered_lease, lifecycle_text_has_control,
    paused_evidence_is_missing, paused_notice_is_invalid, paused_notice_status_is_invalid,
    recovery_attempt_is_unowned, released_home_is_allowed, retained_home_custody_is_invalid,
    select_home_recovery_source, validate_lifecycle_sources, validate_retained_recovery_checks,
    validate_lifecycle_order, validate_lifecycle_retained_records, validate_lifecycle_tail, validate_retained_update,
    LifecycleValidationTail, RetainedUpdateRequest, paused_notice_rule,
};
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::SandboxModelError;
use cma_types::clock::utc_text_result;
use vstd::prelude::*;

verus! {

pub fn check_numbered_home(lease: LeaseObservation) {
    let refused = check_numbered_lifecycle(lease, None, true,
        #[verus_spec(status: SandboxStatus => ensures status is Rotating)]
        || SandboxStatus::Rotating,
    );
    let ghost invalid = match &refused {
        Err(SandboxModelError::InvalidValue { field }) => field@ == "sandbox.lifecycle"@,
        _ => false,
    };
    assert(invalid); // checks numbered_lifecycle_rule with lifecycle_metadata_client::check_numbered_home in lifecycle_metadata::numbered_lifecycle_keeps_lease_home_and_status_order
}

pub fn check_paused_notice() {
    let missing = paused_notice_is_invalid(None);
    assert(!missing); // checks paused_notice_rule with lifecycle_metadata_client::check_paused_notice in lifecycle_metadata::paused_notice_counts_utf8_bytes_and_refuses_controls
}

pub fn check_lifecycle_controls(text: &str)
    requires text@ == seq!['\u{9f}'],
{
    let found = lifecycle_text_has_control(text);
    assert(lifecycle_has_control(text@)) by {
        assert(text@[0] == '\u{9f}');
        assert(lifecycle_control(text@[0]));
    }
    assert(found); // checks lifecycle_control_text_rule with lifecycle_metadata_client::check_lifecycle_controls in lifecycle_metadata::paused_notice_counts_utf8_bytes_and_refuses_controls
}

spec fn home_recovery_refused(result: Result<Option<(String, u64)>, SandboxModelError>) -> bool {
    match result {
        Err(SandboxModelError::InvalidValue { field }) => field@ == "sandbox.home_recovery"@,
        _ => false,
    }
}

pub fn check_home_recovery_source(identity: String, high_water: u64, recorded: u64)
    requires high_water > 0,
{
    let missing = select_home_recovery_source(None::<Option<u64>>, 0, None,
        |_: u64| -> (result: Option<String>) ensures result is None { None },
    );
    assert(missing == Ok(None));

    let unavailable = select_home_recovery_source(Some(None::<u64>), 5, Some(3),
        |_: u64| -> (result: Option<String>) ensures result is None { None },
    );
    assert(home_recovery_refused(unavailable));

    let zero_water = select_home_recovery_source(Some(Some(17)), 0, Some(3),
        |_: u64| -> (result: Option<String>) ensures result is None { None },
    );
    assert(home_recovery_refused(zero_water));

    let missing_identity = |_: u64| -> (result: Option<String>) ensures result is None { None };
    assert(missing_identity.ensures((17u64,), None));
    let failed_identity = select_home_recovery_source(Some(Some(17)), 5, None, missing_identity);
    assert(home_recovery_refused(failed_identity));

    let observe = |attachment: u64| -> (result: Option<String>)
        requires attachment == 17
        ensures result == Some(identity)
    { Some(identity) };
    assert(observe.ensures((17u64,), Some(identity)));
    let source = select_home_recovery_source(Some(Some(17)), high_water, Some(recorded), observe);
    assert(source == Ok(Some((identity, recorded)))); // checks home_recovery_source_rule with lifecycle_metadata_client::check_home_recovery_source in lifecycle_metadata::home_recovery_keeps_the_retained_attachment_and_recorded_generation
}

pub fn check_lifecycle_cancellation() {
    let mut failed = Some(11u64);
    let mut unpublished = Some(12u64);
    let mut attempted = true;
    let mut home = Some(13u64);
    let mut provision = Some(14u64);
    let mut notice = Some("paused".to_owned());
    clear_cancelled_operation(
        &mut failed, &mut unpublished, &mut attempted, &mut home, &mut provision, &mut notice,
    );
    assert(failed is None && unpublished is None && !attempted && home is None && provision is None && notice is None); // checks lifecycle_cancellation_rule with lifecycle_metadata_client::check_lifecycle_cancellation in lifecycle_metadata::cancellation_clears_six_fields_and_is_idempotent
}

pub fn check_numbered_lease_selection(lease: &ActiveOpLease, unrelated: &ActiveOpLease)
    requires lease_facts(lease).1 is UpdateSandboxImage, lease_facts(unrelated).1 is RetireSandbox,
{
    let absent = lifecycle_numbered_lease(None);
    let retiring = lifecycle_numbered_lease(Some(unrelated));
    let update = lifecycle_numbered_lease(Some(lease));
    assert(absent is None && retiring is None && update == Some(lease)); // checks numbered_lease_selection_rule with lifecycle_metadata_client::check_numbered_lease_selection in lifecycle_metadata::numbered_lease_and_recovery_attempt_follow_the_actual_kind
}

pub fn check_numbered_lease_requirement() {
    let rotating = lifecycle_requires_numbered_lease(SandboxStatus::Rotating);
    let paused = lifecycle_requires_numbered_lease(SandboxStatus::Paused);
    assert(rotating && !paused); // checks numbered_lease_requirement_rule with lifecycle_metadata_client::check_numbered_lease_requirement in lifecycle_metadata::numbered_lease_and_recovery_attempt_follow_the_actual_kind
}

pub fn check_recovery_attempt_owner() {
    let missing = recovery_attempt_is_unowned(true, None);
    let update = recovery_attempt_is_unowned(true, Some(MajorOpKind::UpdateSandboxImage));
    let no_attempt = recovery_attempt_is_unowned(false, None);
    assert(missing && !update && !no_attempt); // checks recovery_attempt_owner_rule with lifecycle_metadata_client::check_recovery_attempt_owner in lifecycle_metadata::numbered_lease_and_recovery_attempt_follow_the_actual_kind
}

pub fn check_failed_update_lifecycle() {
    let rotating = || -> (status: SandboxStatus) ensures status is Rotating { SandboxStatus::Rotating };
    let failed = || -> (status: SandboxStatus) ensures status is Failed { SandboxStatus::Failed };
    assert(rotating.ensures((), SandboxStatus::Rotating));
    assert(failed.ensures((), SandboxStatus::Failed));
    let active_update = failed_update_is_invalid(None, rotating);
    let failed_update = failed_update_is_invalid(Some("failed at"), rotating);
    let settled_failure = failed_update_is_invalid(Some("failed at"), failed);
    assert(!active_update && failed_update && !settled_failure); // checks failed_update_lifecycle_rule with lifecycle_metadata_client::check_failed_update_lifecycle in lifecycle_metadata::a_failed_update_checks_the_status_only_when_recorded
}

pub fn check_lifecycle_authority(valid: &str, malformed: &str)
    requires !utc_text_result(valid, None), utc_text_result(malformed, None),
{
    let zero = lifecycle_authority_is_invalid(0, None);
    let new = lifecycle_authority_is_invalid(1, None);
    let saved = lifecycle_authority_is_invalid(1, Some(valid));
    let invalid = lifecycle_authority_is_invalid(1, Some(malformed));
    assert(zero && !new && !saved && invalid); // checks lifecycle_authority_rule with lifecycle_metadata_client::check_lifecycle_authority in lifecycle_metadata::lifecycle_authority_checks_the_retained_completion_stamp
}

pub fn check_paused_notice_status() {
    let active = || -> (status: SandboxStatus) ensures status is Active { SandboxStatus::Active };
    let paused = || -> (status: SandboxStatus) ensures status is Paused { SandboxStatus::Paused };
    assert(active.ensures((), SandboxStatus::Active));
    assert(paused.ensures((), SandboxStatus::Paused));
    let absent = paused_notice_status_is_invalid(None, active);
    let accepted = paused_notice_status_is_invalid(Some("pause"), paused);
    let refused = paused_notice_status_is_invalid(Some("pause"), active);
    assert(!absent && !accepted && refused); // checks paused_notice_status_rule with lifecycle_metadata_client::check_paused_notice_status in lifecycle_metadata::paused_metadata_requires_the_exact_status_and_evidence
}

pub fn check_paused_evidence() {
    let missing = paused_evidence_is_missing(SandboxStatus::Paused, false, false);
    let checkpoint = paused_evidence_is_missing(SandboxStatus::Paused, true, false);
    let home = paused_evidence_is_missing(SandboxStatus::Paused, false, true);
    let running = paused_evidence_is_missing(SandboxStatus::Active, false, false);
    assert(missing && !checkpoint && !home && !running); // checks paused_evidence_rule with lifecycle_metadata_client::check_paused_evidence in lifecycle_metadata::paused_metadata_requires_the_exact_status_and_evidence
}

pub fn check_home_recovery_context() {
    let paused = || -> (status: SandboxStatus) ensures status is Paused { SandboxStatus::Paused };
    let active = || -> (status: SandboxStatus) ensures status is Active { SandboxStatus::Active };
    assert(paused.ensures((), SandboxStatus::Paused));
    assert(active.ensures((), SandboxStatus::Active));
    let standalone = home_recovery_context_is_invalid(None, false, false, false, false, paused);
    let unowned = home_recovery_context_is_invalid(None, false, false, false, false, active);
    let no_interruption = home_recovery_context_is_invalid(
        Some(MajorOpKind::ReviveSandbox), false, false, false, true, active,
    );
    let recovery_attempt = home_recovery_context_is_invalid(
        Some(MajorOpKind::UpdateSandboxImage), false, false, true, true, active,
    );
    assert(!standalone && unowned && no_interruption && !recovery_attempt); // checks home_recovery_context_rule with lifecycle_metadata_client::check_home_recovery_context in lifecycle_metadata::home_recovery_context_checks_its_original_operation_and_pause
}

pub fn check_released_home() {
    let failed = || -> (status: SandboxStatus) ensures status is Failed { SandboxStatus::Failed };
    let active = || -> (status: SandboxStatus) ensures status is Active { SandboxStatus::Active };
    let absent = || -> (result: bool) ensures result { true };
    let present = || -> (result: bool) ensures !result { false };
    assert(failed.ensures((), SandboxStatus::Failed));
    assert(active.ensures((), SandboxStatus::Active));
    let retired = released_home_is_allowed(SandboxStatus::Retired, true, true, active, present);
    let abandoned = released_home_is_allowed(SandboxStatus::Active, false, false, failed, absent);
    let receipt = released_home_is_allowed(SandboxStatus::Active, true, false, failed, absent);
    let pool = released_home_is_allowed(SandboxStatus::Active, false, true, failed, absent);
    let bound = released_home_is_allowed(SandboxStatus::Active, false, false, failed, present);
    let still_active = released_home_is_allowed(SandboxStatus::Active, false, false, active, absent);
    assert(retired && abandoned && !receipt && !pool && !bound && !still_active); // checks released_home_rule with lifecycle_metadata_client::check_released_home in lifecycle_metadata::home_release_and_runtime_attachment_preserve_custody_order
}

pub fn check_retained_home_custody() {
    let retired = || -> (status: SandboxStatus) ensures status is Retired { SandboxStatus::Retired };
    let active = || -> (status: SandboxStatus) ensures status is Active { SandboxStatus::Active };
    let absent = || -> (result: bool) ensures result { true };
    let present = || -> (result: bool) ensures !result { false };
    assert(retired.ensures((), SandboxStatus::Retired));
    assert(active.ensures((), SandboxStatus::Active));
    let detached = retained_home_custody_is_invalid(true, false, true, absent, active);
    let early_release = retained_home_custody_is_invalid(false, true, false, present, active);
    let retained_after_retirement = retained_home_custody_is_invalid(false, false, true, present, retired);
    let attached = retained_home_custody_is_invalid(true, false, false, present, active);
    let released = retained_home_custody_is_invalid(false, true, true, absent, retired);
    assert(detached && early_release && retained_after_retirement && !attached && !released); // checks retained_home_custody_rule with lifecycle_metadata_client::check_retained_home_custody in lifecycle_metadata::home_release_and_runtime_attachment_preserve_custody_order
}

pub fn check_lifecycle_source_validation(first_field: &'static str, second_field: &'static str)
    requires first_field@ != second_field@,
{
    let accepted = || -> (result: Result<(), SandboxModelError>) ensures result == Ok(()) { Ok(()) };
    let first = || -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: first_field })
    { Err(SandboxModelError::InvalidValue { field: first_field }) };
    let second = || -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: second_field })
    { Err(SandboxModelError::InvalidValue { field: second_field }) };
    let ghost first_error = Err(SandboxModelError::InvalidValue { field: first_field });
    let ghost second_error = Err(SandboxModelError::InvalidValue { field: second_field });
    assert(accepted.ensures((), Ok(())));
    assert(first.ensures((), first_error));
    assert(second.ensures((), second_error));
    let early = validate_lifecycle_sources(first, second, accepted, accepted, accepted);
    let later = validate_lifecycle_sources(accepted, accepted, accepted, second, accepted);
    let complete = validate_lifecycle_sources(accepted, accepted, accepted, accepted, accepted);
    assert(early == first_error && later == second_error && complete is Ok); // checks lifecycle_source_validation_rule with lifecycle_metadata_client::check_lifecycle_source_validation in lifecycle_metadata::retained_sources_stop_at_the_exact_first_refusal
}

pub fn check_retained_recovery_order(first_field: &'static str, later_field: &'static str)
    requires first_field@ != later_field@,
{
    let checked = |_: &()| -> (result: Result<(), SandboxModelError>) ensures result == Ok(()) { Ok(()) };
    let first = |_: &()| -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: first_field })
    { Err(SandboxModelError::InvalidValue { field: first_field }) };
    let later = |_: &()| -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: later_field })
    { Err(SandboxModelError::InvalidValue { field: later_field }) };
    let record = &();
    let ghost first_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: first_field });
    let ghost later_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: later_field });
    assert(checked.ensures((record,), Ok(())));
    assert(first.ensures((record,), first_error));
    assert(later.ensures((record,), later_error));
    let early = validate_retained_recovery_checks(Some(record), first, Some(record), later, true, None);
    let next = validate_retained_recovery_checks(None, first, Some(record), later, true, None);
    let owner = validate_retained_recovery_checks(Some(record), checked, None, later, true, None);
    let confirmed = validate_retained_recovery_checks(Some(record), checked, Some(record), checked, true, Some(MajorOpKind::UpdateSandboxImage));
    let ghost unowned = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "sandbox.lifecycle" });
    assert(early == first_error && next == later_error && owner == unowned && confirmed is Ok); // checks retained_recovery_checks_rule with lifecycle_metadata_client::check_retained_recovery_order in lifecycle_metadata::retained_recovery_refuses_before_attempt_ownership_and_update
}

pub fn check_retained_update_order(record_error: &'static str, transition_error: &'static str)
    requires
        record_error@ != "sandbox.lifecycle"@,
        transition_error@ != "sandbox.lifecycle"@,
        record_error@ != transition_error@,
{
    let record = &();
    let request = &7u8;
    let transition = &9u8;
    let rejected = |_: &()| -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: record_error })
    { Err(SandboxModelError::InvalidValue { field: record_error }) };
    let valid = |_: &()| -> (result: Result<(), SandboxModelError>) ensures result == Ok(()) { Ok(()) };
    let rotating = || -> (status: SandboxStatus) ensures status is Rotating { SandboxStatus::Rotating };
    let active = || -> (status: SandboxStatus) ensures status is Active { SandboxStatus::Active };
    let foreign = |retained: &u8, original: &u8| -> (result: Result<(), SandboxModelError>)
        requires *retained == 9, *original == 7,
        ensures result == Err(SandboxModelError::InvalidValue { field: transition_error })
    { Err(SandboxModelError::InvalidValue { field: transition_error }) };
    let ghost malformed = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: record_error });
    let ghost misplaced = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "sandbox.lifecycle" });
    let ghost foreign_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: transition_error });
    assert(rejected.ensures((record,), malformed));
    assert(valid.ensures((record,), Ok(())));
    assert(rotating.ensures((), SandboxStatus::Rotating));
    assert(active.ensures((), SandboxStatus::Active));
    assert(foreign.ensures((transition, request), foreign_error));
    let early = validate_retained_update(record, rejected,
        Some(RetainedUpdateRequest { request, failed_at: Some("failed"), transition: Some(transition) }), rotating, foreign);
    let failed = validate_retained_update(record, valid,
        Some(RetainedUpdateRequest { request, failed_at: Some("failed"), transition: Some(transition) }), rotating, foreign);
    let later = validate_retained_update(record, valid,
        Some(RetainedUpdateRequest { request, failed_at: Some("failed"), transition: Some(transition) }), active, foreign);
    let pending = validate_retained_update(record, valid,
        Some(RetainedUpdateRequest { request, failed_at: None, transition: Some(transition) }), rotating, foreign);
    let no_transition = validate_retained_update(record, valid,
        Some(RetainedUpdateRequest { request, failed_at: None, transition: None }), rotating, foreign);
    let absent = validate_retained_update(record, valid, None, rotating, foreign);
    assert(early == malformed && failed == misplaced && later == foreign_error && pending == foreign_error && no_transition is Ok && absent is Ok); // checks retained_update_order_rule with lifecycle_metadata_client::check_retained_update_order in lifecycle_metadata::retained_update_refusals_precede_interruption_validation
}

pub fn check_lifecycle_retained_records(interruption_error: &'static str, capture_error: &'static str, home_error: &'static str)
    requires interruption_error@ != capture_error@, interruption_error@ != home_error@,
{
    let interruption = &1u8;
    let capture = &2u8;
    let home = &3u8;
    let refused_interruption = |record: &u8| -> (result: Result<(), SandboxModelError>)
        requires *record == 1,
        ensures result == Err(SandboxModelError::InvalidValue { field: interruption_error })
    { Err(SandboxModelError::InvalidValue { field: interruption_error }) };
    let refused_capture = |record: &u8| -> (result: Result<(), SandboxModelError>)
        requires *record == 2,
        ensures result == Err(SandboxModelError::InvalidValue { field: capture_error })
    { Err(SandboxModelError::InvalidValue { field: capture_error }) };
    let refused_home = |record: &u8| -> (result: Result<(), SandboxModelError>)
        requires *record == 3,
        ensures result == Err(SandboxModelError::InvalidValue { field: home_error })
    { Err(SandboxModelError::InvalidValue { field: home_error }) };
    let ghost first_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: interruption_error });
    let ghost second_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: capture_error });
    let ghost last_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: home_error });
    assert(refused_interruption.ensures((interruption,), first_error));
    assert(refused_capture.ensures((capture,), second_error));
    assert(refused_home.ensures((home,), last_error));
    let first = validate_lifecycle_retained_records(Some(interruption), refused_interruption, Some(capture), refused_capture, Some(home), refused_home);
    let second = validate_lifecycle_retained_records(None, refused_interruption, Some(capture), refused_capture, Some(home), refused_home);
    let last = validate_lifecycle_retained_records(None, refused_interruption, None, refused_capture, Some(home), refused_home);
    let absent = validate_lifecycle_retained_records(None, refused_interruption, None, refused_capture, None, refused_home);
    assert(first == first_error && second == second_error && last == last_error && absent is Ok); // checks lifecycle_retained_records_rule with lifecycle_metadata_client::check_lifecycle_retained_records in lifecycle_metadata::retained_interruption_and_checkpoint_refuse_before_home_recovery
}

pub fn check_lifecycle_validation_tail(
    home_field: &'static str,
    checkpoint_field: &'static str,
    rotation_field: &'static str,
    notice: &str,
    malformed_notice: &str,
)
    requires
        home_field@ != "sandbox.lifecycle"@,
        checkpoint_field@ != "sandbox.lifecycle"@,
        rotation_field@ != "sandbox.lifecycle"@,
        home_field@ != checkpoint_field@,
        home_field@ != rotation_field@,
        checkpoint_field@ != rotation_field@,
        paused_notice_rule(Some(notice), false),
        paused_notice_rule(Some(malformed_notice), true),
{
    let home = &7u8;
    let refused_home = |record: &u8| -> (result: Result<(), SandboxModelError>)
        requires *record == 7,
        ensures result == Err(SandboxModelError::InvalidValue { field: home_field })
    { Err(SandboxModelError::InvalidValue { field: home_field }) };
    let refused_checkpoints = || -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: checkpoint_field })
    { Err(SandboxModelError::InvalidValue { field: checkpoint_field }) };
    let refused_rotation = || -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: rotation_field })
    { Err(SandboxModelError::InvalidValue { field: rotation_field }) };
    let accepted = || -> (result: Result<(), SandboxModelError>)
        ensures result == Ok(())
    { Ok(()) };
    let skipped = || -> (status: SandboxStatus)
        requires false,
    { SandboxStatus::Active };
    let active = || -> (status: SandboxStatus)
        ensures status == SandboxStatus::Active,
    { SandboxStatus::Active };
    let paused = || -> (status: SandboxStatus)
        ensures status == SandboxStatus::Paused,
    { SandboxStatus::Paused };

    let ghost home_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: home_field });
    let ghost checkpoint_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: checkpoint_field });
    let ghost rotation_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: rotation_field });
    let ghost invalid = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "sandbox.lifecycle" });
    assert(refused_home.ensures((home,), home_error));
    assert(refused_checkpoints.ensures((), checkpoint_error));
    assert(refused_rotation.ensures((), rotation_error));
    assert(accepted.ensures((), Ok(())));
    assert(active.ensures((), SandboxStatus::Active));
    assert(paused.ensures((), SandboxStatus::Paused));

    let stored = LifecycleValidationTail {
        next_authority: 1, completed_at: None, notice: None,
        has_checkpoint: false, has_recovery: false,
    };
    let missing_authority = LifecycleValidationTail { next_authority: 0, ..stored };
    let early = validate_lifecycle_tail(Some(home), refused_home, missing_authority, refused_checkpoints, refused_rotation, skipped, skipped);
    let authority = validate_lifecycle_tail(None, refused_home, missing_authority, refused_checkpoints, refused_rotation, skipped, skipped);
    let checkpoint = validate_lifecycle_tail(None, refused_home, stored, refused_checkpoints, refused_rotation, skipped, skipped);
    let rotation = validate_lifecycle_tail(None, refused_home, stored, accepted, refused_rotation, skipped, skipped);
    let missing = validate_lifecycle_tail(None, refused_home, stored, accepted, accepted, skipped, paused);
    let active_without_notice = validate_lifecycle_tail(None, refused_home, stored, accepted, accepted, skipped, active);
    let recorded_notice = LifecycleValidationTail { notice: Some(notice), has_checkpoint: true, ..stored };
    let active_with_notice = validate_lifecycle_tail(None, refused_home, recorded_notice, accepted, accepted, active, skipped);
    let malformed = LifecycleValidationTail { notice: Some(malformed_notice), ..recorded_notice };
    let invalid_notice = validate_lifecycle_tail(None, refused_home, malformed, accepted, accepted, skipped, skipped);
    let paused_with_checkpoint = validate_lifecycle_tail(None, refused_home, recorded_notice, accepted, accepted, paused, paused);
    assert(early == home_error && authority == invalid && checkpoint == checkpoint_error && rotation == rotation_error && missing == invalid && active_without_notice == Ok(()) && active_with_notice == invalid && invalid_notice == invalid && paused_with_checkpoint == Ok(())); // checks lifecycle_validation_tail_rule with lifecycle_metadata_client::check_lifecycle_validation_tail in lifecycle_metadata::lifecycle_home_and_final_checks_keep_their_refusal_order
}


pub fn check_lifecycle_validation_order(lease: &ActiveOpLease) {
    let never_numbered = |_: &ActiveOpLease| -> (result: Result<(), SandboxModelError>)
        requires false,
    { Ok(()) };
    let numbered_ok = |_: &ActiveOpLease| -> (result: Result<(), SandboxModelError>)
        ensures result == Ok(()),
    { Ok(()) };
    let numbered_failure = |_: &ActiveOpLease| -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: "numbered" }),
    { Err(SandboxModelError::InvalidValue { field: "numbered" }) };
    let skipped = || -> (result: Result<(), SandboxModelError>)
        requires false,
    { Ok(()) };
    let accepted = || -> (result: Result<(), SandboxModelError>)
        ensures result == Ok(()),
    { Ok(()) };
    let refuses = || -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: "retained check" }),
    { Err(SandboxModelError::InvalidValue { field: "retained check" }) };
    let different_refusal = || -> (result: Result<(), SandboxModelError>)
        ensures result == Err(SandboxModelError::InvalidValue { field: "later check" }),
    { Err(SandboxModelError::InvalidValue { field: "later check" }) };

    let update = &7u8;
    let skipped_update = |_: &u8| -> (result: Result<(), SandboxModelError>)
        requires false,
    { Ok(()) };
    let rejected_update = |record: &u8| -> (result: Result<(), SandboxModelError>)
        requires *record == 7,
        ensures result == Err(SandboxModelError::InvalidValue { field: "retained check" }),
    { Err(SandboxModelError::InvalidValue { field: "retained check" }) };

    let ghost missing = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "sandbox.lifecycle" });
    let ghost numbered = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "numbered" });
    let ghost failure = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "retained check" });
    let ghost later = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "later check" });
    assert(numbered_ok.ensures((lease,), Ok(())));
    assert(numbered_failure.ensures((lease,), numbered));
    assert(accepted.ensures((), Ok(())));
    assert(refuses.ensures((), failure));
    assert(different_refusal.ensures((), later));

    assert(rejected_update.ensures((update,), failure));
    let no_lease = validate_lifecycle_order(SandboxStatus::Rotating, None, never_numbered, skipped, skipped, Some(update), skipped_update, skipped, skipped);
    let bad_lease = validate_lifecycle_order(SandboxStatus::Pausing, Some(lease), numbered_failure, refuses, skipped, Some(update), skipped_update, skipped, skipped);
    let bad_sources = validate_lifecycle_order(SandboxStatus::Reviving, Some(lease), numbered_ok, refuses, different_refusal, Some(update), skipped_update, skipped, skipped);
    let bad_recovery = validate_lifecycle_order(SandboxStatus::Active, Some(lease), never_numbered, accepted, refuses, Some(update), skipped_update, skipped, skipped);
    let bad_update = validate_lifecycle_order(SandboxStatus::Active, None, never_numbered, accepted, accepted, Some(update), rejected_update, different_refusal, skipped);
    let bad_retained = validate_lifecycle_order(SandboxStatus::Active, None, never_numbered, accepted, accepted, None, skipped_update, refuses, different_refusal);
    let bad_tail = validate_lifecycle_order(SandboxStatus::Active, None, never_numbered, accepted, accepted, None, skipped_update, accepted, different_refusal);
    let valid = validate_lifecycle_order(SandboxStatus::Active, None, never_numbered, accepted, accepted, None, skipped_update, accepted, accepted);
    assert(no_lease == missing && bad_lease == numbered && bad_sources == failure && bad_recovery == failure && bad_update == failure && bad_retained == failure && bad_tail == later && valid == Ok(())); // checks lifecycle_validation_order_rule with lifecycle_metadata_client::check_lifecycle_validation_order in lifecycle_metadata::lifecycle_metadata_refuses_the_first_invalid_stage
}

}
