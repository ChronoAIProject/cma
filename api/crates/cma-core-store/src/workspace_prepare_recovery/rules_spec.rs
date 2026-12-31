verus! {

pub open spec fn discarded_lease_rule(kind: MajorOpKind, fence: u64, valid: bool) -> bool {
    valid <==> kind is CreateWorkspace && fence != 0
}

pub open spec fn recovery_custody_rule(custody: RecoveryCustody<'_>, open: bool) -> bool {
    open <==> {
        &&& custody.status is Failed
        &&& custody.ready_at is None
        &&& custody.work_fence is None
        &&& custody.operation is Absent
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

}
