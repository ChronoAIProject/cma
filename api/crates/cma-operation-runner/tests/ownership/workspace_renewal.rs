use cma_operation_runner::{
    memory_write::OrdinaryCustody,
    workspace::renewal::{
        ordinary_renewal_live, plan_memory_workspace_renewal, workspace_renewal_ms,
        MemoryWorkspaceRenewal,
    },
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

#[test]
fn ordinary_renewal_fences_the_holder_and_excludes_expiry_equality() {
    let prior = || OrdinaryCustody {
        holder: "member",
        fence: 7,
        expiry: "11",
    };
    let actual = |holder, fence| OrdinaryCustody {
        holder,
        fence,
        expiry: "10",
    };
    assert!(ordinary_renewal_live(prior(), actual("member", 7), "09"));
    assert!(!ordinary_renewal_live(prior(), actual("member", 7), "10"));
    assert!(!ordinary_renewal_live(prior(), actual("member", 7), "11"));
    assert!(!ordinary_renewal_live(prior(), actual("member", 8), "09"));
    assert!(!ordinary_renewal_live(prior(), actual("peer", 7), "09"));
}

#[test]
fn numbered_renewal_keeps_the_exact_incumbent_and_requires_both_facts() {
    let incumbent = ActiveOpLease::successor(
        None,
        "workspace:one:create".to_owned(),
        MajorOpKind::CreateWorkspace,
        "member".to_owned(),
        1_000,
    )
    .unwrap();
    let create = Some(MajorOpKind::CreateWorkspace);
    let bound = Some(&incumbent);
    assert!(matches!(
        plan_memory_workspace_renewal(None, None, "member", 1_001),
        MemoryWorkspaceRenewal::Ordinary
    ));
    let MemoryWorkspaceRenewal::Paired(renewed) =
        plan_memory_workspace_renewal(create, bound, "member", 1_001)
    else {
        panic!("live exact lease should renew");
    };
    let actual = renewed.observe();
    let prior = incumbent.observe();
    assert_eq!(actual.until_ms, 6_001);
    assert_eq!(actual.id, prior.id);
    assert_eq!(actual.kind, prior.kind);
    assert_eq!(actual.fence, prior.fence);
    assert_eq!(actual.origin, prior.origin);
    assert_eq!(actual.owner, prior.owner);
    assert_eq!(actual.deadline_ms, prior.deadline_ms);
    assert_eq!(actual.phase, prior.phase);
    for refusal in [
        plan_memory_workspace_renewal(create, None, "member", 1_001),
        plan_memory_workspace_renewal(None, bound, "member", 1_001),
        plan_memory_workspace_renewal(Some(MajorOpKind::RemoveWorkspace), bound, "member", 1_001),
        plan_memory_workspace_renewal(create, bound, "peer", 1_001),
        plan_memory_workspace_renewal(create, bound, "member", prior.until_ms),
    ] {
        assert!(matches!(refusal, MemoryWorkspaceRenewal::Refused));
    }
}

#[test]
fn parsed_seconds_conversion_is_exact_and_total() {
    assert_eq!(workspace_renewal_ms(None), None);
    assert_eq!(workspace_renewal_ms(Some(0)), Some(0));
    assert_eq!(workspace_renewal_ms(Some(1)), Some(1_000));
    assert_eq!(
        workspace_renewal_ms(Some(9_223_372_036_854_775)),
        Some(9_223_372_036_854_775_000)
    );
    assert_eq!(workspace_renewal_ms(Some(9_223_372_036_854_776)), None);
    assert_eq!(workspace_renewal_ms(Some(u64::MAX)), None);
}
