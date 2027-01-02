use cma_operation_runner::{
    fenced_timeout::create_workspace_memory_creation::memory_workspace_creation,
    memory_effect::MemoryPreparation,
    writer::{ClaimRequest, LeasePlan},
};
use cma_sandbox_domain::lease::MajorOpKind;

#[test]
fn memory_creation_keeps_original_numbered_identity() {
    let first = || MemoryPreparation {
        preparing: true,
        resolved_commit_present: false,
        prepare_recovery_present: false,
        attempts: 0,
        work_lease_present: false,
        next_work_fence: 1,
    };
    let request = |member: &str, now| ClaimRequest {
        holder: member.to_owned(),
        now_ms: now,
    };
    let LeasePlan::Replace(lease) =
        memory_workspace_creation("wks_first", first(), None, request("member", 1000))
    else {
        panic!("first preparation must create custody");
    };
    assert_eq!(lease.op_id, "workspace:wks_first:create");
    assert_eq!(lease.op_kind, MajorOpKind::CreateWorkspace);
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.deadline_at_ms, 181000);
    assert!(matches!(
        memory_workspace_creation(
            "wks_first",
            MemoryPreparation {
                work_lease_present: true,
                ..first()
            },
            None,
            request("member", 1000)
        ),
        LeasePlan::Decline
    ));
    assert!(matches!(
        memory_workspace_creation("other", first(), Some(&lease), request("member", 1000)),
        LeasePlan::Resume
    ));
    assert!(matches!(
        memory_workspace_creation("other", first(), Some(&lease), request("other", 1000)),
        LeasePlan::Decline
    ));
    let LeasePlan::Replace(next) = memory_workspace_creation(
        "other",
        first(),
        Some(&lease),
        request("other", lease.lease_until_ms),
    ) else {
        panic!("expired lease must transfer at equality");
    };
    assert_eq!(next.op_id, lease.op_id);
    assert_eq!(next.owner_member, "other");
    assert_eq!(next.op_fence, 2);
    assert_eq!(next.originating_fence(), 1);
    assert_eq!(next.deadline_at_ms, lease.deadline_at_ms);
}
