verus! {

pub open spec fn quota_release_flag_rule(observed: Result<Option<bool>, ()>, result: SlotReleaseFlag) -> bool {
    match result {
        SlotReleaseFlag::Released => observed == Ok(Some(true)),
        SlotReleaseFlag::Unreleased => observed == Ok(None) || observed == Ok(Some(false)),
        SlotReleaseFlag::Malformed => observed is Err,
    }
}

pub open spec fn quota_release_operation_rule<'a>(observed: QuotaOperation<'a>, result: Option<Option<&'a str>>) -> bool {
    match result {
        Some(None) => observed is Historical,
        Some(Some(operation)) => observed == QuotaOperation::Native(operation),
        None => observed is Missing || observed is Malformed,
    }
}

pub open spec fn quota_release_shape_rule(fields: usize, exact: bool) -> bool {
    exact <==> fields == 2
}

pub open spec fn quota_positive_fence_rule(fence: u64, ready: bool) -> bool {
    ready <==> 0 < fence
}

pub open spec fn exact_quota_native_lineage(
    origin: &str, current_op: &str, release: u64, admitted: u64, current_fence: u64,
) -> bool {
    admitted <= current_fence
        && (if origin@ == current_op@ { release == admitted } else { release < admitted })
}

pub open spec fn quota_native_lineage_rule(
    origin: &str, current_op: &str, release: u64, admitted: Option<i64>, current_fence: u64, accepted: Option<bool>,
) -> bool {
    accepted == match admitted {
        Some(fence) if fence < 0 => None,
        Some(fence) => Some(exact_quota_native_lineage(origin, current_op, release, fence as u64, current_fence)),
        None => Some(exact_quota_native_lineage(origin, current_op, release, current_fence, current_fence)),
    }
}

pub open spec fn quota_historical_fence_rule(next: i64, fence: Option<u64>) -> bool {
    match fence {
        Some(fence) => fence > 0 && fence as int + 1 == next as int,
        None => next <= 1,
    }
}

pub open spec fn quota_historical_lineage_rule(stored: u64, predecessor: u64, matches: bool) -> bool {
    matches <==> stored == predecessor
}

pub open spec fn quota_historical_source_rule(status: &str, allowed: bool) -> bool {
    allowed <==> status@ == "failed"@
}

pub open spec fn quota_exact_acknowledgement(
    recorded: QuotaOperation<'_>, expected: Option<&str>, actual_fence: i64, original_fence: i64,
) -> bool {
    actual_fence == original_fence && (match (recorded, expected) {
        (QuotaOperation::Historical, None) => true,
        (QuotaOperation::Native(recorded), Some(expected)) => recorded@ == expected@,
        _ => false,
    })
}

pub open spec fn quota_acknowledgement_rule(
    recorded: QuotaOperation<'_>, expected: Option<&str>, actual_fence: i64, original_fence: i64, accepted: bool,
) -> bool {
    accepted <==> quota_exact_acknowledgement(recorded, expected, actual_fence, original_fence)
}

pub open spec fn quota_owner_fence_rule(fence: i64, valid: bool) -> bool {
    valid <==> fence >= 0
}

pub open spec fn quota_updated_once_rule(count: u64, matched: bool) -> bool {
    matched <==> count == 1
}

}
