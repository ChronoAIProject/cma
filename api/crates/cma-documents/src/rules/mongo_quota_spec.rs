verus! {

pub open spec fn quota_read_result(enabled: bool, activation: Option<bool>, result: QuotaRead) -> bool {
    &&& (result is Disabled) == !enabled
    &&& (result is ReadActivation) == (enabled && activation is None)
    &&& (result is NotReady) == (enabled && activation == Some(false))
    &&& (result is ReadOwner) == (enabled && activation == Some(true))
}

pub open spec fn quota_observed_usage_result(
    owner: Option<Result<[u64; 3], DocumentError>>, result: Result<[u64; 3], DocumentError>,
) -> bool {
    &&& owner is Some ==> result == owner->Some_0
    &&& owner is None ==> result is Ok && result->Ok_0[0] == 0 && result->Ok_0[1] == 0 && result->Ok_0[2] == 0
}

pub open spec fn quota_bound_generation_result(
    configured: bool, namespace: bool, present: bool, stored: Option<bool>,
    result: Result<(bool, bool), DocumentError>,
) -> bool {
    let enabled = configured || present && stored == Some(true);
    let invalid = !configured && present && stored is None;
    result == if invalid { Err(DocumentError::Corrupt) } else { Ok((enabled, enabled || namespace)) }
}

pub open spec fn quota_attempt_budget_result(result: QuotaAttemptBudget) -> bool {
    result.attempts == 32 && result.exhausted == DocumentError::Unavailable
}

pub open spec fn quota_retry_delay_result(attempt: u64, result: u64) -> bool {
    result as int == if attempt < 16 { attempt + 1 } else { 16 }
}

pub open spec fn owner_admission_result(source: &DocumentSourceReservation, result: OwnerAdmission) -> bool {
    &&& result.owner@ == source.owner_hash@
    &&& result.document@ == source.document_id@
    &&& result.digest@ == source.sha256@
    &&& result.fence_increment == 1
    &&& result.initial_usage[0] == 0 && result.initial_usage[1] == 0 && result.initial_usage[2] == 0
    &&& result.schema == 1
}

pub open spec fn grant_retry_scale(attempt: u32) -> int {
    if attempt == 1 { 2 } else if attempt == 2 { 4 } else if attempt == 3 { 8 } else { 16 }
}

pub open spec fn grant_retry_divisor(attempt: u32) -> u64 {
    if attempt == 1 { 9_223_372_036_854_775_808 }
    else if attempt == 2 { 4_611_686_018_427_387_904 }
    else if attempt == 3 { 2_305_843_009_213_693_952 }
    else { 1_152_921_504_606_846_976 }
}

pub open spec fn grant_retry_delay_result(attempt: u32, seed: u64, result: Option<u64>) -> bool {
    if 1 <= attempt && attempt <= 4 {
        let scale = grant_retry_scale(attempt);
        // Rotate the high bits into the low nibble beside the retained low bits.
        let high_bits = seed as int / (grant_retry_divisor(attempt) as int);
        let low_bits = (seed as int % (16int / scale)) * scale;
        result is Some && result->Some_0 as int == 5 * scale + high_bits + low_bits
    } else {
        result is None
    }
}

pub open spec fn quota_attempt_action_result(error: QuotaAttemptError, result: QuotaAttemptAction) -> bool {
    let retries = match error {
        QuotaAttemptError::BodyDriver { retryable } => retryable,
        QuotaAttemptError::Commit { retryable, unknown } => retryable || unknown,
        QuotaAttemptError::BodyDomain(_) => false,
    };
    &&& (result is AbortAndRetry) == retries
    &&& match error {
        QuotaAttemptError::BodyDomain(error) => result == QuotaAttemptAction::AbortAndReturn(error),
        QuotaAttemptError::BodyDriver { retryable } => !retryable ==> result == QuotaAttemptAction::AbortAndReturn(DocumentError::Unavailable),
        QuotaAttemptError::Commit { .. } => !retries ==> result == QuotaAttemptAction::Return(DocumentError::Unavailable),
    }
}

pub open spec fn generation_probe_result(enabled: bool, result: GenerationProbe) -> bool {
    (result is Read) == enabled
}

pub open spec fn reservation_generation_write_result(
    enabled: bool, observation: GenerationObservation, result: Result<bool, DocumentError>,
) -> bool {
    result == match (enabled, observation) {
        (true, GenerationObservation::Read(Ok(stored))) => Ok(!stored),
        (true, GenerationObservation::Read(Err(error))) => Err(error),
        (false, GenerationObservation::Skipped) => Ok(false),
        _ => Err(DocumentError::Corrupt),
    }
}

pub open spec fn document_charge_probe_result(object: Option<bool>, result: DocumentChargeProbe) -> bool {
    (result is Read) == (object is None)
}

pub open spec fn quota_binding_plan_result(
    configured: bool, installed: bool, flag_present: bool, stored: Option<bool>,
    namespace: Option<&str>, result: Result<QuotaBindingPlan, DocumentError>,
) -> bool {
    let invalid = !configured && flag_present && stored is None;
    let generation = configured || flag_present && stored == Some(true);
    let bound = generation || installed;
    if invalid {
        result == Err(DocumentError::Corrupt)
    } else if bound && namespace is None {
        result == Err(DocumentError::Unavailable)
    } else {
        result is Ok && result->Ok_0.generation_writes == generation
            && result->Ok_0.namespace == (if bound { namespace } else { None })
    }
}

pub open spec fn reservation_write_result(
    deleted: bool, object: Option<bool>, document: DocumentChargeObservation, usage: [u64; 3],
    limits: [u64; 3], source: &DocumentSourceReservation, generations: bool,
    result: Result<ReservationWrite, DocumentError>,
) -> bool {
    if deleted {
        result == Err(DocumentError::NotFound)
    } else {
        match (object, document) {
            (Some(true), DocumentChargeObservation::Skipped) =>
                result == Ok(ReservationWrite::Existing(ReserveSource { already_charged: true, generations })),
            (None, DocumentChargeObservation::Read(charge)) if charge != Some(false) => {
                let first = charge is None;
                let debit = [if first { 1u64 } else { 0u64 }, source.bytes, 1u64];
                match result {
                    Err(error) => super::quota_result(usage, debit, limits, Err(error)),
                    Ok(ReservationWrite::New { insert_document, open_slot, debit: actual, reserve }) => {
                        &&& super::quota_result(usage, debit, limits, Ok(()))
                        &&& insert_document == first
                        &&& open_slot == (first && generations)
                        &&& actual@ == debit@
                        &&& reserve == (ReserveSource { already_charged: false, generations })
                    },
                    _ => false,
                }
            },
            _ => result == Err(DocumentError::Corrupt),
        }
    }
}
}
