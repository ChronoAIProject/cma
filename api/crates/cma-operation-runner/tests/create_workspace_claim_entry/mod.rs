use cma_operation_runner::{fenced_timeout::create_workspace_claim_entry::*, writer::WorkSchedule};
use cma_sandbox_domain::status::WorkspaceStatus;

#[test]
fn ordinary_proposal_keeps_custody_and_error_priority() {
    let schedule = |ready_at, lease_until| WorkSchedule {
        status: WorkspaceStatus::Preparing,
        ready_at,
        lease_until,
    };
    let good = workspace_ordinary_proposal(
        schedule("a", Some("b")),
        7,
        9,
        "member".into(),
        "b",
        "c".into(),
    )
    .unwrap();
    assert_eq!((good.revision, good.fence, good.next_fence), (8, 9, 10));
    assert_eq!(
        (good.holder.as_str(), good.expiry.as_str()),
        ("member", "c")
    );
    for (ready_at, holder, until, existing) in [
        ("c", "member", "c", None),
        ("a", "", "c", None),
        ("a", "member", "b", None),
        ("a", "member", "c", Some("c")),
    ] {
        assert!(matches!(
            workspace_ordinary_proposal(
                schedule(ready_at, existing),
                u64::MAX,
                u64::MAX,
                holder.into(),
                "b",
                until.into()
            ),
            Err(WorkspaceOrdinaryProposalError::InvalidLease)
        ));
    }
    assert!(matches!(
        workspace_ordinary_proposal(
            schedule("a", None),
            u64::MAX,
            u64::MAX,
            "member".into(),
            "b",
            "c".into()
        ),
        Err(WorkspaceOrdinaryProposalError::FenceExhausted)
    ));
    assert!(matches!(
        workspace_ordinary_proposal(
            schedule("a", None),
            u64::MAX,
            9,
            "member".into(),
            "b",
            "c".into()
        ),
        Err(WorkspaceOrdinaryProposalError::RevisionExhausted)
    ));
}

#[test]
fn numbered_row_preserves_read_refusal_and_exact_row() {
    assert!(matches!(
        workspace_numbered_row::<u64, u64>(Err(19)),
        Err(WorkspaceNumberedReadError::Driver(19))
    ));
    assert!(matches!(
        workspace_numbered_row::<u64, u64>(Ok(None)),
        Err(WorkspaceNumberedReadError::Missing)
    ));
    assert!(matches!(
        workspace_numbered_row::<u64, u64>(Ok(Some(7))),
        Ok(7)
    ));
}

#[test]
fn server_clock_refusal_precedes_the_lease_route() {
    assert!(matches!(
        workspace_numbered_clock::<u64>(WorkspaceStatus::Preparing, Ok(101)),
        Ok(WorkspaceNumberedRoute::Creation(101))
    ));
    assert!(matches!(
        workspace_numbered_clock::<u64>(WorkspaceStatus::Removing, Ok(103)),
        Ok(WorkspaceNumberedRoute::Removal(103))
    ));
    assert!(matches!(
        workspace_numbered_clock::<u64>(WorkspaceStatus::Preparing, Err(19)),
        Err(19)
    ));
}
