verus! {

pub open spec fn runtime_activity_lease_kind_rule(
    subject: ActivityLeaseSubject, kind: MajorOpKind, allowed: bool,
) -> bool {
    allowed <==> match kind {
        MajorOpKind::PauseSandbox | MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage =>
            subject is Sandbox || subject is Agent,
        MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox | MajorOpKind::RetireSandbox =>
            subject is Sandbox,
        MajorOpKind::StartAgent | MajorOpKind::Turn | MajorOpKind::StopAgent
            | MajorOpKind::RestartAgent | MajorOpKind::DeleteAgent => subject is Agent,
        MajorOpKind::CreateWorkspace | MajorOpKind::RemoveWorkspace => subject is Workspace,
    }
}

pub open spec fn runtime_activity_lease_bounds_rule(
    current: u64, originating: u64, until_ms: i64, deadline_ms: i64, valid: bool,
) -> bool {
    valid <==> 1 <= originating <= current && 0 <= until_ms && 0 <= deadline_ms
}

pub open spec fn runtime_activity_lease_admission_rule(
    subject: ActivityLeaseSubject, kind: MajorOpKind, current: u64, originating: u64,
    until_ms: i64, deadline_ms: i64, valid: bool,
) -> bool {
    valid <==> (runtime_activity_lease_kind_rule(subject, kind, true)
        && runtime_activity_lease_bounds_rule(current, originating, until_ms, deadline_ms, true))
}

}
