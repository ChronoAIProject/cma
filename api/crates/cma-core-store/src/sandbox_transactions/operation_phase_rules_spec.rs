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

pub open spec fn missing_claim_rule(fence: FenceCheck, refused: Confirmed<()>) -> bool {
    &&& (refused is StaleFence) == (fence is StaleFence)
    &&& (refused is Superseded) == !(fence is StaleFence)
}

pub open spec fn marker_admission_rule(
    cause: Option<RollbackCause>, applies: bool, admission: MarkerAdmission,
) -> bool {
    &&& (admission is Superseded) == (cause is None)
    &&& (admission is Conflict) == (cause is Some && !applies)
    &&& admission matches MarkerAdmission::Admitted(admitted) ==> cause == Some(admitted)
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

} // verus!
