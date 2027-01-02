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
        MarkerAdmission::Conflict => cause is Some
            && (exists |holds: bool| #[trigger] applies.ensures((cause->0,), holds) && !holds),
        MarkerAdmission::Admitted(plan) => {
            &&& cause == Some(plan.cause)
            &&& exists |holds: bool| #[trigger] applies.ensures((plan.cause,), holds) && holds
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

pub open spec fn sandbox_recorded_cause_rule<C, E>(
    observed: Option<Result<C, E>>, result: Result<C, RecordedCauseRefusal<E>>,
) -> bool {
    match result {
        Err(RecordedCauseRefusal::Missing) => observed is None,
        Err(RecordedCauseRefusal::Malformed(error)) => observed == Some(Err(error)),
        Ok(cause) => observed == Some(Ok(cause)),
    }
}

} // verus!
