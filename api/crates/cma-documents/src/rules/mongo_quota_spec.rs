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

pub open spec fn quota_attempt_budget_result(result: u64) -> bool {
    result == 32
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

pub open spec fn charge_range_result(source: &DocumentSourceReservation, result: ChargeRange) -> bool {
    &&& result.owner@ == source.owner_hash@
    &&& result.document@ == source.document_id@
    &&& result.kind@ == "object"@
    &&& result.end_suffix@ == "g"@
    &&& result.start_operator@ == "$gte"@
    &&& result.end_operator@ == "$lt"@
}

pub open spec fn publication_slot_result(source: &DocumentSourceReservation, result: PublicationSlot) -> bool {
    &&& result.owner@ == source.owner_hash@
    &&& result.document@ == source.document_id@
    &&& result.kind@ == "document_publication"@
    &&& result.schema == 1
}

pub open spec fn settlement_owner_result(
    source: &DocumentSourceReservation, removed: u64, active: bool, other: bool, slot: bool,
    result: Result<SettlementOwner, DocumentError>,
) -> bool {
    let release = !active && !other && slot;
    match result {
        Err(error) => removed != 1 && error == DocumentError::Corrupt,
        Ok(plan) => {
            &&& removed == 1
            &&& plan.owner@ == source.owner_hash@
            &&& plan.delete_document == release
            &&& plan.documents == if release { 1i64 } else { 0i64 }
            &&& plan.bytes as int == source.bytes as int
            &&& plan.objects == 1
            &&& plan.sufficient_operator@ == "$gte"@
            &&& plan.changes@.len() == 3
            &&& plan.changes@[0] as int == -(plan.documents as int)
            &&& plan.changes@[1] as int == -(plan.bytes as int)
            &&& plan.changes@[2] as int == -(plan.objects as int)
        },
    }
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

}
