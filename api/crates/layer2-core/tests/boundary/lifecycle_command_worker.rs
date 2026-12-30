use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};
use layer2_core::sandbox::store::lifecycle_command_worker::{
    lifecycle_command_held, pause_command_worker_lease, CommandKey,
};

#[test]
fn pause_origin_still_holds_the_exact_settled_pause_lease() {
    let pause = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let revive = ActiveOpLease::successor(
        Some(&pause),
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();

    for status in [SandboxStatus::Pausing, SandboxStatus::Paused] {
        assert_eq!(
            pause_command_worker_lease(status, Some(&pause)),
            Some(&pause)
        );
        assert!(pause_command_worker_lease(status, Some(&revive)).is_none());
        assert!(pause_command_worker_lease(status, None).is_none());
    }
    for status in [
        SandboxStatus::Reviving,
        SandboxStatus::Active,
        SandboxStatus::Retiring,
    ] {
        assert!(pause_command_worker_lease(status, Some(&pause)).is_none());
    }
}

#[test]
fn only_the_exact_reserved_agent_command_is_held() {
    let command = CommandKey {
        id: "command",
        agent: "agent",
    };
    let same_agent = CommandKey {
        id: "younger",
        ..command
    };
    let same_id = CommandKey {
        agent: "another-agent",
        ..command
    };

    assert!(lifecycle_command_held(command, Some(command), None));
    assert!(lifecycle_command_held(
        command,
        Some(same_agent),
        Some(command)
    ));
    assert!(!lifecycle_command_held(
        command,
        Some(same_agent),
        Some(same_id)
    ));
    assert!(!lifecycle_command_held(command, None, None));
}
