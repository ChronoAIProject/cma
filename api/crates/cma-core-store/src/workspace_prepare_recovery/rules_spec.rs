verus! {

pub open spec fn discarded_lease_rule(kind: MajorOpKind, fence: u64, valid: bool) -> bool {
    valid <==> kind is CreateWorkspace && fence != 0
}

pub open spec fn recovery_custody_rule(custody: RecoveryCustody<'_>, open: bool) -> bool {
    open <==> {
        &&& custody.status is Failed
        &&& custody.ready_at is None
        &&& custody.work_fence is None
        &&& (custody.operation is Missing || custody.operation is Null)
    }
}

pub open spec fn discarded_failure_rule(
    class: Option<&str>, discarded: &str, lease_fence: Option<u64>, evidenced: bool,
) -> bool {
    match class {
        Some(name) => evidenced <==> (name@ == discarded@ ==> lease_fence is Some),
        None => evidenced,
    }
}

pub open spec fn recovery_slot_rule(reserved: Option<u64>, maximum: u64, available: bool) -> bool {
    match reserved {
        Some(count) => available <==> count < maximum,
        None => available,
    }
}

pub open spec fn prepare_field_rule(null: Option<bool>, field: StoredField) -> bool {
    &&& (field is Missing <==> null is None)
    &&& (field is Stored <==> null == Some(false))
}

pub open spec fn prepare_recovery_count_rule(removed_at: StoredField, counted: bool) -> bool {
    !counted <==> removed_at is Missing || removed_at is Null
}

pub open spec fn recovery_failure_rule(failure: RecoveryFailure, conflicts: bool) -> bool {
    conflicts <==> failure == RecoveryFailure::ParentLock { not_ready: true }
        || failure == RecoveryFailure::Replacement { duplicate_key: true }
}
}
