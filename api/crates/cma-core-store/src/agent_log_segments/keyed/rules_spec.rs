verus! {

pub open spec fn keyed_attempt_clear_rule<T>(pending: Option<&T>, clear: bool) -> bool {
    clear == (pending is None)
}

pub open spec fn keyed_attempt_fence_rule(stored: StoredFence, next: Option<i64>) -> bool {
    match next {
        Some(next) => match stored {
            StoredFence::Absent => next == 1,
            StoredFence::Int64(value) => value > 0 && next == value + 1,
            StoredFence::Other => false,
        },
        None => match stored {
            StoredFence::Absent => false,
            StoredFence::Int64(value) => value <= 0 || value == i64::MAX,
            StoredFence::Other => true,
        },
    }
}

pub open spec fn keyed_admission_kind_rule(rollover: Option<bool>, kind: Option<AdmissionKind>) -> bool {
    match kind {
        Some(AdmissionKind::Activation) => rollover is None,
        Some(AdmissionKind::Rollover) => rollover == Some(true),
        Some(AdmissionKind::CapacityRecovery) => false,
        None => rollover == Some(false),
    }
}

pub open spec fn keyed_index_check_rule(kind: AdmissionKind, checks: bool) -> bool {
    checks == (kind is Activation)
}

pub open spec fn keyed_prepared_source_rule<P>(
    kind: AdmissionKind, permit: Option<P>, source: PreparedSource<P>,
) -> bool {
    match source {
        PreparedSource::Stage(used) => permit == Some(used),
        PreparedSource::Segmented => permit is None && kind is Rollover,
        PreparedSource::Refused => permit is None && !(kind is Rollover),
    }
}

#[verifier::prophetic]
pub open spec fn keyed_settlement_rule<'a, P, F: Fn(&'a P, &'a P) -> bool>(
    recorded: Option<&'a P>, attempted: &'a P, equal: F, settled: Settlement,
) -> bool {
    match (settled, recorded) {
        (Settlement::Settled, Some(recorded)) => equal.ensures((recorded, attempted), true),
        (Settlement::Changed, Some(recorded)) => equal.ensures((recorded, attempted), false),
        (Settlement::Unresolved, None) => true,
        _ => false,
    }
}

}
