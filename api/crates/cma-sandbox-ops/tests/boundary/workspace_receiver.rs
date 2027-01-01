use std::cmp::Ordering;

use cma_sandbox_domain::status::SandboxStatus::*;

use cma_sandbox_ops::workspace_worker::receiver_rules::{
    workspace_receiver_handle_matches, workspace_receiver_lease_live,
    workspace_receiver_parent_allowed,
};

#[test]
fn receiver_confirmation_only_applies_to_bootstrapped_parents() {
    assert!(workspace_receiver_parent_allowed(Active));
    assert!(workspace_receiver_parent_allowed(Provisioning));
    for status in [
        Pausing, Paused, Reviving, Rotating, Retiring, Failed, Retired,
    ] {
        assert!(!workspace_receiver_parent_allowed(status));
    }
}

#[test]
fn receiver_is_bound_to_the_exact_handle() {
    assert!(workspace_receiver_handle_matches("runtime", "runtime"));
    assert!(!workspace_receiver_handle_matches(
        "runtime",
        "another-runtime"
    ));
    assert!(!workspace_receiver_handle_matches("runtime", ""));
}

#[test]
fn receiver_expiration_is_exclusive() {
    assert!(workspace_receiver_lease_live(Ordering::Less));
    assert!(!workspace_receiver_lease_live(Ordering::Equal));
    assert!(!workspace_receiver_lease_live(Ordering::Greater));
}

#[tokio::test(start_paused = true)]
async fn confirmation_keeps_the_original_owner() {
    use cma_sandbox_ops::workspace_worker::receiver_owner::{
        confirm_workspace_owner, ObservedWorkspaceReceiver, WorkspaceCustodyRead, WorkspaceOwner,
    };
    use layer2_core::sandbox::SandboxStatus;
    use layer3_adapter::RuntimeHandle;
    use std::{cell::Cell, future::ready, time::Duration};
    use tokio::time::Instant;

    let (mut parent, _) = super::runtime_authority_fixture();
    let runtime = RuntimeHandle::new("original");
    let deadline = Instant::now() + Duration::from_secs(2);
    let calls = Cell::new(0);
    let clock = Cell::new(0);
    for (custody, status, read, now, expected) in [
        (None, SandboxStatus::Paused, Ok(None), deadline, "unowned"),
        (
            Some(5),
            SandboxStatus::Paused,
            Ok(None),
            deadline,
            "refused",
        ),
        (
            Some(5),
            SandboxStatus::Provisioning,
            Ok(None),
            deadline,
            "refused",
        ),
        (
            Some(5),
            SandboxStatus::Active,
            Err("unavailable"),
            deadline,
            "refused",
        ),
        (
            Some(5),
            SandboxStatus::Active,
            Ok(Some("foreign")),
            deadline,
            "refused",
        ),
        (
            Some(5),
            SandboxStatus::Active,
            Ok(Some("original")),
            deadline,
            "refused",
        ),
        (
            Some(5),
            SandboxStatus::Active,
            Ok(Some("original")),
            deadline - Duration::from_nanos(1),
            "confirmed",
        ),
    ] {
        parent.status = status;
        let outcome = confirm_workspace_owner(
            custody,
            &parent,
            &runtime,
            |custody| {
                assert_eq!(custody, 5);
                calls.set(calls.get() + 1);
                ready(WorkspaceCustodyRead::Confirmed(read.map(|handle| {
                    handle.map(|handle| ObservedWorkspaceReceiver {
                        receiver: 91,
                        handle: RuntimeHandle::new(handle),
                        valid_until: deadline,
                    })
                })))
            },
            || {
                clock.set(clock.get() + 1);
                now
            },
        )
        .await;
        match outcome {
            WorkspaceOwner::Unowned => assert_eq!(expected, "unowned"),
            WorkspaceOwner::Refused => assert_eq!(expected, "refused"),
            WorkspaceOwner::Confirmed(custody, receiver) => {
                assert_eq!(expected, "confirmed");
                assert_eq!((custody, receiver), (5, 91));
            }
        }
    }
    assert_eq!(calls.get(), 5);
    assert_eq!(clock.get(), 2);
}
