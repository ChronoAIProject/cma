verus! {

pub open spec fn confirmed_transition_rule(outcome: TransitionOutcome, confirmed: Confirmed<()>) -> bool {
    &&& (confirmed is Applied) == (outcome is Applied)
    &&& (confirmed is StaleFence) == (outcome is StaleFence)
    &&& (confirmed is Superseded) == (outcome is Superseded)
}

pub open spec fn fence_refusal_rule<T>(fence: FenceCheck, refusal: Option<Confirmed<T>>) -> bool {
    &&& (refusal is None) == (fence is Current)
    &&& fence is StaleFence ==> refusal == Some(Confirmed::<T>::StaleFence)
    &&& fence is Superseded ==> refusal == Some(Confirmed::<T>::Superseded)
}

pub open spec fn missing_claim_rule<T>(fence: FenceCheck, refused: Confirmed<T>) -> bool {
    &&& (refused is StaleFence) == (fence is StaleFence)
    &&& (refused is Superseded) == !(fence is StaleFence)
}

/// The cause that the marker keeps.
pub open spec fn marker_cause_of(recorded: Option<RollbackCause>, named: Option<RollbackCause>) -> Option<RollbackCause> {
    if recorded is Some { recorded } else { named }
}

#[verifier::prophetic]
pub open spec fn marker_admission_rule<A: FnOnce(RollbackCause) -> bool>(
    recorded: Option<RollbackCause>, named: Option<RollbackCause>, applies: A, admission: MarkerAdmission,
) -> bool {
    let cause = marker_cause_of(recorded, named);
    match admission {
        MarkerAdmission::Superseded => cause is None,
        MarkerAdmission::Conflict => cause is Some && applies.ensures((cause->0,), false),
        MarkerAdmission::Admitted(plan) => {
            &&& cause == Some(plan.cause) && applies.ensures((plan.cause,), true)
            &&& (plan.phase is FencingRollback) == (recorded is Some)
            &&& (plan.phase is Executing) == (recorded is None)
            &&& plan.awaits_deadline == (recorded is None && plan.cause is Deadline)
        },
    }
}

pub open spec fn marker_parks_update_rule(kind: MajorOpKind, parks: bool) -> bool {
    parks == (kind is UpdateSandboxImage)
}

pub open spec fn marker_awaits_deadline_rule(cause: RollbackCause, waits: bool) -> bool {
    !waits == (cause is EffectRefused || cause is CreateCredentialExpiry)
}

pub open spec fn marker_saves_usage_rule(written: &Confirmed<()>, parked: bool, saves: bool) -> bool {
    saves == (parked && written is Applied)
}

pub open spec fn marker_receipt_rule<T>(written: Confirmed<()>, receipt: T, result: Confirmed<T>) -> bool {
    &&& written is Applied ==> result == Confirmed::Applied(receipt)
    &&& written is Replayed ==> result == Confirmed::Replayed(receipt)
    &&& (written is StaleFence) == (result is StaleFence)
    &&& (written is Superseded) == (result is Superseded)
}

pub open spec fn marker_cause_rule<F>(
    marker: Confirmed<RollbackMarker<F>>, cause: Confirmed<RollbackCause>,
) -> bool {
    &&& marker matches Confirmed::Applied(recorded) ==> cause == Confirmed::Applied(recorded.cause)
    &&& marker matches Confirmed::Replayed(recorded) ==> cause == Confirmed::Replayed(recorded.cause)
    &&& (marker is StaleFence) == (cause is StaleFence)
    &&& (marker is Superseded) == (cause is Superseded)
}

pub open spec fn retry_admission_rule(
    ready_at_ms: i64, deadline_at_ms: i64, attempt: u32, retry: RetryAdmission,
) -> bool {
    &&& (retry is PastDeadline) == (deadline_at_ms < ready_at_ms)
    &&& (retry is Exhausted) == (ready_at_ms <= deadline_at_ms && attempt == u32::MAX)
    &&& retry matches RetryAdmission::Attempt(next) ==> next == attempt + 1
}

pub open spec fn refreshed_fence_rule(current: u64, held: u64, serves: bool) -> bool {
    serves == (held == current)
}

pub open spec fn parking_row_rule<R>(kind: MajorOpKind, recorded: Option<R>, row: ParkingRow<R>) -> bool {
    match row {
        ParkingRow::Unneeded => !(kind is UpdateSandboxImage),
        ParkingRow::Recorded(row) => kind is UpdateSandboxImage && recorded == Some(row),
        ParkingRow::Ready => kind is UpdateSandboxImage && recorded is None,
    }
}

pub open spec fn marker_write_rule<S>(recorded: bool, parking: Parking<S>, write: MarkerWrite<S>) -> bool {
    let parked = parking matches Parking::Read(Some(_));
    match write {
        MarkerWrite::Superseded => parking is Missing,
        MarkerWrite::Replay => recorded && !(parking is Missing) && !parked,
        MarkerWrite::Write(Some(next)) => parking == Parking::Read(Some(next)),
        MarkerWrite::Write(None) => !recorded && !(parking is Missing) && !parked,
    }
}

#[verifier::prophetic]
pub open spec fn update_parking_rule<T, U, F, E, G: FnOnce() -> Result<U, E>, H: FnOnce(T, U) -> bool>(
    admitted: Option<T>, retained: G, same: H, phase: Option<OpExecPhase>, failure: Option<Option<F>>,
    parking: Result<UpdateParking<F>, E>,
) -> bool {
    let judged = |answer: bool| exists|target: U| admitted is Some
        && #[trigger] retained.ensures((), Ok::<U, E>(target)) && same.ensures((admitted->0, target), answer);
    let parked = phase == Some(OpExecPhase::FencingRollback) && failure is Some && failure->0 is Some;
    match parking {
        Err(error) => admitted is Some && retained.ensures((), Err::<U, E>(error)),
        Ok(UpdateParking::NotAdmitted) => admitted is None,
        Ok(UpdateParking::Disagrees) => judged(false),
        Ok(UpdateParking::Conflict) => judged(true) && (phase is None || failure is None),
        Ok(UpdateParking::AlreadyParked) => judged(true) && parked,
        Ok(UpdateParking::Park(prior)) => judged(true) && phase is Some && failure == Some(prior) && !parked,
    }
}

pub open spec fn parked_predecessor_rule<S>(
    parked: Option<(S, u64)>, replaced: Result<Option<(S, u64)>, FirstRevision>,
) -> bool {
    match replaced {
        Err(_) => parked is Some && (parked->0).1 == 0,
        Ok(None) => parked is None,
        Ok(Some(previous)) => parked is Some && previous.0 == (parked->0).0 && previous.1 + 1 == (parked->0).1,
    }
}

pub open spec fn parked_failure_rule<F>(parked: Option<Option<F>>, failure: Option<F>) -> bool {
    match failure {
        Some(failure) => parked == Some(Some(failure)),
        None => parked is None || parked->0 is None,
    }
}

pub open spec fn marker_readback_rule<F>(marker: RollbackMarker<F>, readback: MarkerReadback<F>) -> bool {
    match readback {
        MarkerReadback::Phase => marker.failure is None,
        MarkerReadback::Exact { cause, failure } => marker.cause == cause && marker.failure == Some(failure),
    }
}

/// The cause that counts has one judgement.
#[verifier::prophetic]
pub open spec fn marker_answers<A: FnOnce(RollbackCause) -> bool>(
    recorded: Option<RollbackCause>, named: Option<RollbackCause>, applies: A,
) -> bool {
    marker_cause_of(recorded, named) matches Some(cause) ==> crate::rules::answers_one_result_to(applies, cause)
}

/// An admitted update has one reading of its target, and a target that was read has one comparison.
#[verifier::prophetic]
pub open spec fn update_parking_answers<T, U, E, G: FnOnce() -> Result<U, E>, H: FnOnce(T, U) -> bool>(
    admitted: Option<T>, retained: G, same: H,
) -> bool {
    admitted matches Some(admitted) ==> {
        &&& crate::rules::answers_one_result(retained)
        &&& forall|target: U| #[trigger] retained.ensures((), Ok::<U, E>(target))
            ==> crate::rules::answers_one_result_for(same, admitted, target)
    }
}

} // verus!

verus! {
pub open spec fn stored_cause_rule<C>(stored: Option<C>, cause: Result<C, MissingCause>) -> bool {
    match stored {
        Some(recorded) => cause == Ok::<C, MissingCause>(recorded),
        None => cause is Err,
    }
}
}
