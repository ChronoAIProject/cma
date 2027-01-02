use cma_operation_runner::fenced_timeout::create_terminal_store_rules::{
    create_forward_revision, create_prior_session_action, create_prior_session_shape,
    create_publication_guard, create_publication_retry, create_publication_timestamp,
    create_replay_outcome, create_replay_start, create_reservation_recovery, create_reservation_write,
    create_rollback_startup, create_slot_release_origin, create_unmatched_reservation,
    create_publication_guard_result, publication_reservation_one_answer,
    CreatePriorSessionAction, CreatePriorSessionObservation, CreatePublicationAttempt,
    CreatePublicationGuard, CreatePublicationGuardStep, CreateReplayCustody, CreateReplayRead, CreateReservationWrite,
    CreateRetryObservation,
};
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::SandboxStatus};
use vstd::prelude::*;

verus! {

/// The same reservation observation has one answer.
proof fn create_publication_guard_has_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    guard: CreatePublicationGuard<'a, T>, same: F, one: CreatePublicationGuardStep, other: CreatePublicationGuardStep,
)
    requires
        publication_reservation_one_answer(guard, same),
        create_publication_guard_result(guard, same, one),
        create_publication_guard_result(guard, same, other),
    ensures
        one == other,
{
}

pub fn check_create_publication_guard(held: bool, expected: &u64, retained: &u64) {
    let same = |left: &u64, right: &u64| -> (equal: bool) ensures equal == (*left == *right) {
        *left == *right
    };
    let snapshot = CreatePublicationGuard::InSnapshot { expected, observed: Some(retained) };
    let exact_snapshot = CreatePublicationGuard::InSnapshot { expected, observed: Some(expected) };
    proof {
        assert(same.requires((expected, retained)));
        assert(same.requires((expected, expected)));
        assert(same.ensures((expected, retained), *expected == *retained));
        assert(same.ensures((expected, expected), *expected == *expected));
        assert(forall |one: bool, other: bool|
            #[trigger] same.ensures((expected, retained), one)
                && #[trigger] same.ensures((expected, retained), other) ==> one == other);
        assert(forall |one: bool, other: bool|
            #[trigger] same.ensures((expected, expected), one)
                && #[trigger] same.ensures((expected, expected), other) ==> one == other);
        assert(publication_reservation_one_answer(snapshot, same));
        assert(publication_reservation_one_answer(exact_snapshot, same));
    }
    let first = create_publication_guard(CreatePublicationGuard::BeforeStart { held_under_live_custody: held }, same);
    let second = create_publication_guard(snapshot, same);
    let missing = create_publication_guard(CreatePublicationGuard::InSnapshot { expected, observed: None }, same);
    let exact = create_publication_guard(exact_snapshot, same);
    proof {
        assert(create_publication_guard_result(snapshot, same, second));
        assert(create_publication_guard_result(exact_snapshot, same, exact));
        assert((exists |answer: bool| #[trigger] same.ensures((expected, retained), answer) && answer)
            <==> *expected == *retained);
        assert(exists |answer: bool| #[trigger] same.ensures((expected, expected), answer) && answer);
    }
    assert((first is Start <==> held) && (second is Stage <==> *expected == *retained) && missing is Refuse && exact is Stage); // checks create_publication_guard_result with create_terminal_store_client::check_create_publication_guard in fenced_timeout::create_terminal_store::publication_checks_the_same_reservation_before_start_and_staging
}

pub fn check_create_prior_session_shape(fields: usize, width: Option<usize>) {
    let valid = create_prior_session_shape(fields, width);
    let exact = create_prior_session_shape(1, Some(16));
    let extra = create_prior_session_shape(2, Some(16));
    let malformed = create_prior_session_shape(1, None);
    assert((valid <==> fields == 1 && width == Some(16)) && exact && !extra && !malformed); // checks create_prior_session_shape_result with create_terminal_store_client::check_create_prior_session_shape in fenced_timeout::create_terminal_store::prior_publication_session_ends_only_for_exact_recovered_authority
}

pub fn check_create_prior_session_action(acknowledged: bool) {
    let result = create_prior_session_action::<u64>(CreatePriorSessionObservation::Ended(acknowledged));
    let foreign = create_prior_session_action(CreatePriorSessionObservation::Authority { recoverable: false, different_session: Some(7u64) });
    let prior = create_prior_session_action(CreatePriorSessionObservation::Authority { recoverable: true, different_session: Some(7u64) });
    let same = create_prior_session_action::<u64>(CreatePriorSessionObservation::Authority { recoverable: true, different_session: None });
    assert((result is Replace <==> acknowledged) && foreign is Withhold && (prior matches CreatePriorSessionAction::End(session) && session == 7) && same is Replace); // checks create_prior_session_action_result with create_terminal_store_client::check_create_prior_session_action in fenced_timeout::create_terminal_store::prior_publication_session_ends_only_for_exact_recovered_authority
}

pub fn check_create_forward_revision(
    actual: &str, expected: &str, phase: OpExecPhase, status: SandboxStatus,
    generation: u64, revision: u64,
) {
    let result = create_forward_revision(actual, expected, phase, status, generation, revision);
    let selected = create_forward_revision("sandbox", "sandbox", OpExecPhase::Executing, SandboxStatus::Provisioning, 1, u64::MAX - 1);
    let overflow = create_forward_revision("sandbox", "sandbox", OpExecPhase::Executing, SandboxStatus::Provisioning, 1, u64::MAX);
    let wrong_generation = create_forward_revision("sandbox", "sandbox", OpExecPhase::Executing, SandboxStatus::Provisioning, 2, 40);
    let ghost eligible = actual@ == expected@ && phase is Executing && status is Provisioning && generation == 1 && revision < u64::MAX;
    assert((result is Some <==> eligible) && (result matches Some(next) ==> next as int == revision as int + 1) && selected == Some(u64::MAX) && overflow is None && wrong_generation is None); // checks create_forward_revision_result with create_terminal_store_client::check_create_forward_revision in fenced_timeout::create_terminal_store::forward_revision_is_checked_under_the_original_parent
}

pub fn check_create_reservation_recovery(
    current: CreatePublicationAttempt<'_>, earlier: CreatePublicationAttempt<'_>,
) {
    proof {
        reveal_strlit("create");
        reveal_strlit("successor");
        reveal_strlit("original");
    }
    let inspected = create_reservation_recovery(current, earlier, None);
    let done = create_reservation_recovery(current, earlier, Some(false));
    let busy = create_reservation_recovery(current, earlier, Some(true));
    let now = CreatePublicationAttempt {
        operation: "create", member: "successor", fence: 2, epoch: 4, deadline_ms: 30_000,
    };
    let before = CreatePublicationAttempt {
        operation: "create", member: "original", fence: 1, epoch: 3, deadline_ms: 30_000,
    };
    let prior = create_reservation_recovery(now, before, Some(false));
    let wrong_deadline = create_reservation_recovery(now, CreatePublicationAttempt { deadline_ms: 30_001, ..before }, Some(false));
    let tied_other_holder = create_reservation_recovery(now, CreatePublicationAttempt { fence: 2, ..before }, None);
    assert((done is Recover ==> (inspected is CheckRunning && current.operation@ == earlier.operation@ && current.deadline_ms == earlier.deadline_ms)) && !(busy is Recover) && prior is Recover && wrong_deadline is Withhold && tied_other_holder is Withhold); // checks create_reservation_recovery_result with create_terminal_store_client::check_create_reservation_recovery in fenced_timeout::create_terminal_store::reservation_recovery_requires_current_or_older_custody_and_the_original_operation
}

pub fn check_create_slot_release_origin(
    resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase,
    operation: &str, admitted: u64, current: u64,
) {
    proof { reveal_strlit("create"); }
    let result = create_slot_release_origin(resource, kind, phase, operation, admitted, current);
    let original = create_slot_release_origin(&OperationResource::Sandbox, MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback, "create", 17, 18);
    let invalid = create_slot_release_origin(&OperationResource::Sandbox, MajorOpKind::ClaimPreparedSandbox, OpExecPhase::FencingRollback, "create", 19, 18);
    let executing = create_slot_release_origin(&OperationResource::Sandbox, MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing, "create", 17, 18);
    assert((result matches Some(identity) ==> identity.0@ == operation@ && identity.1 == admitted && admitted <= current) && (original matches Some(identity) && identity.0@ == "create"@ && identity.1 == 17) && invalid is None && executing is None); // checks create_slot_release_origin_result with create_terminal_store_client::check_create_slot_release_origin in fenced_timeout::create_terminal_store::rollback_releases_only_the_original_create_slot
}

pub fn check_create_publication_retry(attempt: usize, limit: usize, deadline: i64, now_ms: i64) {
    let wake = create_publication_retry(attempt, limit, deadline, CreateRetryObservation::AfterSleep { now_ms });
    let before = create_publication_retry(2, 3, 31_000, CreateRetryObservation::BeforeSleep { now_ms: 30_979, delay_ms: 20 });
    let equal = create_publication_retry(2, 3, 31_000, CreateRetryObservation::BeforeSleep { now_ms: 30_980, delay_ms: 20 });
    let equal_wake = create_publication_retry(2, 3, 31_000, CreateRetryObservation::AfterSleep { now_ms: 31_000 });
    let last = create_publication_retry(3, 3, 31_000, CreateRetryObservation::BeforeDelay);
    assert((wake is Retry <==> (attempt < limit && now_ms < deadline)) && before is Sleep && equal is Stop && equal_wake is Stop && last is Stop); // checks create_publication_retry_result with create_terminal_store_client::check_create_publication_retry in fenced_timeout::create_terminal_store::contention_retry_stops_at_the_original_deadline
}

pub fn check_create_replay_start(requested: i64, observed: Option<i64>) {
    let selected = create_replay_start(requested, observed);
    let missing = create_replay_start(18, None);
    let next_writer = create_replay_start(18, Some(19));
    let exact = create_replay_start(18, Some(18));
    assert((selected is ReadReceipt <==> observed == Some(requested)) && missing is Superseded && next_writer is StaleFence && exact is ReadReceipt); // checks create_replay_start_result with create_terminal_store_client::check_create_replay_start in fenced_timeout::create_terminal_store::terminal_readback_refuses_another_writer_before_receipt_lookup
}

pub fn check_create_replay_outcome(
    expected: CreateReplayCustody<'_>, lease: CreateReplayCustody<'_>, terminal_fence: Option<i64>,
) {
    let ghost agrees = lease.operation@ == expected.operation@ && lease.kind as u8 == expected.kind as u8
        && lease.owner@ == expected.owner@ && lease.fence == expected.fence && lease.phase as u8 == expected.phase as u8
        && (terminal_fence matches Some(fence) && fence as int == expected.fence as int);
    let selected = create_replay_outcome(expected, CreateReplayRead::Match { lease, terminal_fence });
    let observed = CreateReplayCustody { operation: "create", kind: MajorOpKind::ClaimPreparedSandbox, owner: "writer", fence: 18, phase: OpExecPhase::Executing };
    let replay = create_replay_outcome(observed, CreateReplayRead::Match { lease: observed, terminal_fence: Some(18) });
    let missing_lease = create_replay_outcome(observed, CreateReplayRead::MissingLease);
    let wrong_fence = create_replay_outcome(observed, CreateReplayRead::Match { lease: observed, terminal_fence: Some(17) });
    let held = create_replay_outcome(observed, CreateReplayRead::Miss { terminal_fence: None, holds_reservation: true });
    let superseded = create_replay_outcome(observed, CreateReplayRead::Miss { terminal_fence: Some(18), holds_reservation: true });
    assert((selected is Replayed <==> agrees) && replay is Replayed && missing_lease is Corrupt && wrong_fence is Corrupt && held is Withheld && superseded is Superseded); // checks create_replay_outcome_result with create_terminal_store_client::check_create_replay_outcome in fenced_timeout::create_terminal_store::terminal_readback_binds_the_second_read_and_retains_an_unsettled_session
}

pub fn check_create_publication_timestamp(observed: Option<Result<&str, u8>>) {
    let selected = create_publication_timestamp("proposed", observed);
    let replay = create_publication_timestamp::<u8>("proposed", Some(Ok("original")));
    let missing = create_publication_timestamp::<u8>("proposed", None);
    let corrupt = create_publication_timestamp("proposed", Some(Err(31u8)));
    assert((observed matches Some(saved) ==> selected == saved) && replay == Ok("original") && missing == Ok("proposed") && corrupt == Err(31u8)); // checks create_publication_timestamp_result with create_terminal_store_client::check_create_publication_timestamp in fenced_timeout::create_terminal_store::publication_time_comes_from_the_original_terminal
}

pub fn check_create_rollback_startup(startup: Option<u64>) {
    let prepared = create_rollback_startup("parent", "parent", SandboxStatus::Provisioning, MajorOpKind::ClaimPreparedSandbox, startup);
    let accepted = create_rollback_startup("parent", "parent", SandboxStatus::Provisioning, MajorOpKind::ClaimPreparedSandbox, Some(73u64));
    let missing = create_rollback_startup::<u64>("parent", "parent", SandboxStatus::Provisioning, MajorOpKind::ClaimPreparedSandbox, None);
    let foreign = create_rollback_startup("parent", "parent", SandboxStatus::Provisioning, MajorOpKind::ProvisionSandbox, Some(73u64));
    assert((prepared is Some <==> startup is Some) && accepted == Some(Some(73u64)) && missing is None && foreign is None); // checks create_rollback_startup_result with create_terminal_store_client::check_create_rollback_startup in fenced_timeout::create_terminal_store::rollback_requires_the_original_prepared_startup_witness
}

pub fn check_create_reservation_write(write: Result<Option<u64>, u8>) {
    let result = create_reservation_write(write);
    let reserved = create_reservation_write::<u64, u8>(Ok(Some(41)));
    let no_match = create_reservation_write::<u64, u8>(Ok(None));
    let unknown = create_reservation_write::<u64, u8>(Err(13));
    assert((result is ReadCustody <==> write matches Ok(None)) && reserved is Reserved && no_match is ReadCustody && (unknown matches CreateReservationWrite::Failed(error) && error == 13)); // checks create_reservation_write_result with create_terminal_store_client::check_create_reservation_write in fenced_timeout::create_terminal_store::reservation_cas_miss_reads_custody_but_a_write_failure_withholds
}

pub fn check_create_unmatched_reservation(live: bool) {
    let result = create_unmatched_reservation(live);
    let retained = create_unmatched_reservation(true);
    let lost = create_unmatched_reservation(false);
    assert((result is ReadTerminal <==> !live) && retained is Withhold && lost is ReadTerminal); // checks create_unmatched_reservation_result with create_terminal_store_client::check_create_unmatched_reservation in fenced_timeout::create_terminal_store::reservation_cas_miss_reads_custody_but_a_write_failure_withholds
}

}
