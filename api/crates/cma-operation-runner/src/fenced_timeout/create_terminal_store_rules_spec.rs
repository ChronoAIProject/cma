verus! {

pub open spec fn create_forward_revision_result(
    operation: &str, parent: &str, phase: OpExecPhase, status: SandboxStatus,
    generation: u64, revision: u64, result: Option<u64>,
) -> bool {
    &&& (result is Some <==> (operation@ == parent@
        && phase is Executing && status is Provisioning && generation == 1
        && revision < u64::MAX))
    &&& (result matches Some(next) ==> next as int == revision as int + 1)
}

pub open spec fn valid_recorded_attempt(earlier: CreatePublicationAttempt) -> bool {
    earlier.fence > 0 && earlier.epoch > 0 && earlier.member@.len() > 0
        && earlier.operation@.len() > 0
}

pub open spec fn within_publication_custody(
    current: CreatePublicationAttempt, earlier: CreatePublicationAttempt,
) -> bool {
    &&& earlier.fence <= current.fence
    &&& (earlier.fence == current.fence ==> (
        earlier.member@ == current.member@ && earlier.epoch <= current.epoch))
}

pub open spec fn create_reservation_recovery_result(
    current: CreatePublicationAttempt, earlier: CreatePublicationAttempt,
    running: Option<bool>, result: CreateReservationRecovery,
) -> bool {
    let inspect = valid_recorded_attempt(earlier) && within_publication_custody(current, earlier);
    let same_operation = earlier.operation@ == current.operation@
        && earlier.deadline_ms == current.deadline_ms;
    let returned = running matches Some(active) && !active;
    &&& (result is Invalid <==> !valid_recorded_attempt(earlier))
    &&& (result is CheckRunning <==> (inspect && running is None))
    &&& (result is Recover <==> (inspect && returned && same_operation))
}

pub open spec fn create_reservation_write_result<T, E>(
    write: Result<Option<T>, E>, outcome: CreateReservationWrite<E>,
) -> bool {
    &&& (outcome is Reserved <==> write matches Ok(Some(_)))
    &&& (outcome is ReadCustody <==> write matches Ok(None))
    &&& (outcome matches CreateReservationWrite::Failed(error) ==> write == Err(error))
}

pub open spec fn create_prior_session_shape_result(fields: usize, uuid_width: Option<usize>, valid: bool) -> bool {
    valid <==> (fields, uuid_width) == (1usize, Some(16usize))
}

pub open spec fn create_prior_session_action_result<L>(
    observed: CreatePriorSessionObservation<L>, action: CreatePriorSessionAction<L>,
) -> bool {
    match observed {
        CreatePriorSessionObservation::Authority { recoverable, different_session } => {
            &&& (action is Withhold <==> !recoverable)
            &&& (action is Replace <==> (recoverable && different_session is None))
            &&& (action matches CreatePriorSessionAction::End(original) ==>
                different_session == Some(original))
        },
        CreatePriorSessionObservation::Ended(confirmed) => {
            &&& (action is Replace <==> confirmed)
            &&& (action is Withhold <==> !confirmed)
        },
    }
}

pub open spec fn create_unmatched_reservation_result(
    live: bool, outcome: CreateUnmatchedReservation,
) -> bool {
    outcome is ReadTerminal <==> !live
}

#[verifier::prophetic]
pub open spec fn publication_reservation_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    guard: CreatePublicationGuard<'a, T>, same: F,
) -> bool {
    guard matches CreatePublicationGuard::InSnapshot { expected, observed: Some(retained) } ==> {
        &&& same.requires((expected, retained))
        &&& exists |answer: bool| #[trigger] same.ensures((expected, retained), answer)
        &&& forall |left: bool, right: bool|
            #[trigger] same.ensures((expected, retained), left)
                && #[trigger] same.ensures((expected, retained), right) ==> left == right
    }
}

#[verifier::prophetic]
pub open spec fn create_publication_guard_result<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    guard: CreatePublicationGuard<'a, T>, same: F, step: CreatePublicationGuardStep,
) -> bool {
    let may_start = guard matches CreatePublicationGuard::BeforeStart { held_under_live_custody }
        && held_under_live_custody;
    let may_stage = guard matches CreatePublicationGuard::InSnapshot { expected, observed: Some(retained) }
        && (exists |answer: bool| #[trigger] same.ensures((expected, retained), answer) && answer);
    &&& (step is Start <==> may_start)
    &&& (step is Stage <==> may_stage)
}

pub open spec fn create_slot_release_origin_result(
    resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase,
    operation: &str, admitted_fence: u64, current_fence: u64,
    result: Option<(&str, u64)>,
) -> bool {
    let release = resource is Sandbox && (kind is ProvisionSandbox || kind is ClaimPreparedSandbox)
        && phase is FencingRollback && operation@.len() > 0
        && 0 < admitted_fence <= current_fence;
    &&& (result is Some <==> release)
    &&& (result matches Some(origin) ==> origin.0@ == operation@ && origin.1 == admitted_fence)
}

pub open spec fn create_publication_retry_result(
    attempt: usize, limit: usize, deadline: i64,
    observation: CreateRetryObservation, step: CreateRetryStep,
) -> bool {
    let sleep_open = observation matches CreateRetryObservation::BeforeSleep { now_ms, delay_ms }
        && (i64::MIN as int) < deadline
        && (now_ms as int + delay_ms as int) < deadline;
    let ready = observation matches CreateRetryObservation::AfterSleep { now_ms } && now_ms < deadline;
    &&& (step is ReadDelay <==> (attempt < limit && observation is BeforeDelay))
    &&& (step is Sleep <==> (attempt < limit && sleep_open))
    &&& (step is Retry <==> (attempt < limit && ready))
}

pub open spec fn create_replay_start_result(
    requested: i64, observed: Option<i64>, step: CreateReplayStart,
) -> bool {
    (step is Superseded <==> observed is None)
        && (step is ReadReceipt <==> observed == Some(requested))
}

pub open spec fn create_replay_lease_identity(lease: CreateReplayCustody) -> (Seq<char>, u8, Seq<char>, u64, u8) {
    (lease.operation@, lease.kind as u8, lease.owner@, lease.fence, lease.phase as u8)
}

pub open spec fn create_replay_outcome_result(
    expected: CreateReplayCustody, read: CreateReplayRead, result: CreateReplayOutcome,
) -> bool {
    let exact = read matches CreateReplayRead::Match { lease, terminal_fence }
        && create_replay_lease_identity(lease) == create_replay_lease_identity(expected)
        && (terminal_fence matches Some(fence) && fence as int == expected.fence as int);
    let owed = read matches CreateReplayRead::Miss { terminal_fence, holds_reservation }
        && holds_reservation
        && !(terminal_fence matches Some(fence) && fence as int == expected.fence as int);
    &&& (result is Replayed <==> exact)
    &&& (result is Corrupt <==> (read is MissingLease || (read is Match && !exact)))
    &&& (result is Withheld <==> owed)
}

pub open spec fn create_publication_timestamp_result<E>(
    proposed: &str, observed: Option<Result<&str, E>>, result: Result<&str, E>,
) -> bool {
    &&& (observed is None ==> result == Ok(proposed))
    &&& (observed matches Some(saved) ==> result == saved)
}

pub open spec fn create_rollback_startup_result<T>(
    sandbox: &str, parent: &str, status: SandboxStatus, kind: MajorOpKind, startup: Option<T>,
    result: Option<Option<T>>,
) -> bool {
    &&& (result is Some <==> (sandbox@ == parent@ && status is Provisioning
        && ((kind is ClaimPreparedSandbox) <==> startup is Some)))
    &&& (result matches Some(selected) ==> selected == startup)
}

}
