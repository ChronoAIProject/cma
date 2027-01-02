verus! {

pub open spec fn retired_status_rule(status: &str, retired: bool) -> bool {
    retired <==> status@ == "retired"@ || status@ == "deleted"@ || status@ == "removed"@
}

pub open spec fn retirement_fence_rule(stored: StoredLease, fence: Result<RetirementFence, FenceRefusal>) -> bool {
    match stored {
        StoredLease::Absent => fence == Ok::<_, FenceRefusal>(RetirementFence { current: None, next: 1 }),
        StoredLease::Fence(value) => if value < 0 {
            fence == Err::<RetirementFence, _>(FenceRefusal::InvalidFence)
        } else if value == i64::MAX {
            fence == Err::<RetirementFence, _>(FenceRefusal::Exhausted)
        } else {
            fence matches Ok(taken) && taken.current == Some(value) && taken.next as int == value + 1
        },
        StoredLease::Unfenced => fence == Err::<RetirementFence, _>(FenceRefusal::InvalidFence),
        StoredLease::Other => fence == Err::<RetirementFence, _>(FenceRefusal::InvalidLease),
    }
}

pub open spec fn retirement_condition_rule(current: Option<i64>, condition: RetirementCondition) -> bool {
    &&& condition.fence.0@ == "op_lease.op_fence"@
    &&& condition.fence.1 == current
    &&& condition.closed.0@ == "status"@
    &&& condition.closed.1[0]@ == "retired"@
    &&& condition.closed.1[1]@ == "deleted"@
    &&& condition.closed.1[2]@ == "removed"@
}

pub open spec fn update_matched_rule(matched: u64, confirmed: bool) -> bool {
    confirmed == (matched > 0)
}

pub open spec fn retirement_stored_lease_rule(field: LeaseCell, stored: StoredLease) -> bool {
    match field {
        LeaseCell::Missing | LeaseCell::Null => stored is Absent,
        LeaseCell::Record(FenceCell::Int32(value)) => stored == StoredLease::Fence(value as i64),
        LeaseCell::Record(FenceCell::Int64(value)) => stored == StoredLease::Fence(value),
        LeaseCell::Record(FenceCell::Missing | FenceCell::Null | FenceCell::Other) =>
            stored is Unfenced,
        LeaseCell::Other => stored is Other,
    }
}

pub open spec fn readable_fence_rule(stored: StoredLease, value: Result<Option<i64>, FenceRefusal>) -> bool {
    match stored {
        StoredLease::Absent => value == Ok(None),
        StoredLease::Fence(fence) => {
            &&& (fence >= 0 ==> value == Ok(Some(fence)))
            &&& (fence < 0 ==> value == Err(FenceRefusal::InvalidFence))
        },
        StoredLease::Unfenced => value == Err(FenceRefusal::InvalidFence),
        StoredLease::Other => value == Err(FenceRefusal::InvalidLease),
    }
}

pub open spec fn unmatched_write_rule(readback: FenceCheck, outcome: UnmatchedWrite) -> bool {
    (outcome is StaleFence) <==> (readback is StaleFence)
}

pub open spec fn preemption_row_rule<T, E>(row: Option<(T, Result<&str, E>)>, selected: Option<T>) -> bool {
    match row {
        None => selected is None,
        Some((value, status)) => {
            let terminal = status matches Ok(text) && retired_status_rule(text, true);
            &&& (terminal ==> selected is None)
            &&& (!terminal ==> selected == Some(value))
        },
    }
}

pub open spec fn path_descendant(path: Seq<u8>, parent: Seq<u8>) -> bool {
    &&& parent.len() < path.len()
    &&& path[parent.len() as int] == b'.'
    &&& parent == path.take(parent.len() as int)
}

pub open spec fn descendant_path_rule(path: &[u8], parent: &[u8], inside: bool) -> bool {
    inside <==> path_descendant(path@, parent@)
}

pub open spec fn protected_path_rule(path: &str, protected: &str, overlap: bool) -> bool {
    overlap <==> path@ == protected@
        || path_descendant(path.spec_bytes(), protected.spec_bytes())
        || path_descendant(protected.spec_bytes(), path.spec_bytes())
}

pub open spec fn update_fields_rule<T>(operator: &str, fields: Option<T>, result: Result<T, MutationRefusal>) -> bool {
    match fields {
        None => result == Err(MutationRefusal::DocumentRequired),
        Some(fields) => {
            let operator = operator.spec_bytes();
            let prefixed = operator.len() > 0 && operator[0] == b'$';
            &&& (prefixed ==> result == Ok(fields))
            &&& (!prefixed ==> result == Err(MutationRefusal::OperatorRequired))
        },
    }
}

pub open spec fn mutation_path_rule(
    operator: &str, source: &str, string_value: Option<&str>, protected: &str,
    result: Result<(), MutationRefusal>,
) -> bool {
    let denied = protected_path_rule(source, protected, true)
        || (operator@ == "$rename"@
            && (string_value matches Some(target) && protected_path_rule(target, protected, true)));
    &&& (denied ==> result == Err(MutationRefusal::ProtectedField))
    &&& (!denied ==> result == Ok(()))
}

pub open spec fn additional_lifecycle_predicate_rule<T>(predicate: T, empty: bool, additional: Option<T>) -> bool {
    &&& (empty ==> additional is None)
    &&& (!empty ==> additional == Some(predicate))
}

pub open spec fn fence_diagnostic_rule(stored: StoredLease, refusal: FenceRefusal, message: &str) -> bool {
    match refusal {
        FenceRefusal::InvalidFence => if stored is Fence {
            message@ == "op_fence must not be negative"@
        } else {
            message@ == "invalid stored op_fence"@
        },
        FenceRefusal::InvalidLease => message@ == "invalid stored op_lease"@,
        FenceRefusal::Exhausted => message@ == "op_fence exceeds the BSON integer range"@,
    }
}

pub open spec fn mutation_diagnostic_rule(refusal: MutationRefusal, message: &str) -> bool {
    match refusal {
        MutationRefusal::DocumentRequired => message@ == "expected an update document"@,
        MutationRefusal::OperatorRequired => message@ == "expected an update operator"@,
        MutationRefusal::ProtectedField => message@ == "guarded mutation touches a protected lifecycle field"@,
    }
}

}
