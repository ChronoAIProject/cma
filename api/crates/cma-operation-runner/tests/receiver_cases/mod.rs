use cma_sandbox_domain::lease::OpExecPhase;

use cma_operation_runner::receiver::{
    provider_object_frame_matches, receiver_claim_context_matches, receiver_operation_expiry,
    receiver_operation_renews, ReceiverClaim, ReceiverIdentity, ReceiverQuiescence,
    ReceiverResource,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

#[test]
fn receiver_claim_requires_same_resource_and_complete_target() {
    assert!(provider_object_frame_matches(None, None));
    assert!(provider_object_frame_matches(
        Some(("uid", "1")),
        Some(("uid", "1"))
    ));
    assert!(!provider_object_frame_matches(
        Some(("uid", "1")),
        Some(("uid", "2"))
    ));
    assert!(!provider_object_frame_matches(
        Some(("uid", "1")),
        Some(("other", "1"))
    ));
    assert!(!provider_object_frame_matches(None, Some(("uid", "1"))));

    let lease = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::PauseSandbox,
        "owner".into(),
        1,
    )
    .unwrap();
    let retained = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Agent("agent"),
        target: ReceiverQuiescence::AgentSlot {
            runtime: "runtime",
            boot: "boot",
            slot: "slot",
            fence: 7,
        },
        lease: &lease,
        epoch: 1,
        generation: 2,
        attempt: 3,
    };
    assert!(receiver_claim_context_matches(
        retained,
        ReceiverClaim {
            epoch: 9,
            ..retained
        }
    ));
    for changed in [
        ReceiverClaim {
            resource: ReceiverResource::Workspace("agent"),
            ..retained
        },
        ReceiverClaim {
            resource: ReceiverResource::Agent("other"),
            ..retained
        },
        ReceiverClaim {
            target: ReceiverQuiescence::AgentSlot {
                runtime: "runtime",
                boot: "boot",
                slot: "slot",
                fence: 8,
            },
            ..retained
        },
        ReceiverClaim {
            target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
                runtime: "runtime",
                boot: "boot",
                home: "slot",
            }),
            ..retained
        },
    ] {
        assert!(!receiver_claim_context_matches(retained, changed));
    }
}

#[test]
fn revive_readback_requires_same_context_and_forward_lease() {
    let lease = ActiveOpLease::successor(
        None,
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let renewed = lease.renew(2_000).unwrap();
    let pinned = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime",
            boot: "boot",
            home: "home",
        }),
        lease: &lease,
        epoch: 2,
        generation: 3,
        attempt: 4,
    };
    let extending = ReceiverClaim {
        lease: &renewed,
        ..pinned
    };
    assert!(receiver_operation_renews(pinned, pinned));
    assert!(receiver_operation_renews(extending, pinned));
    assert!(!receiver_operation_renews(pinned, extending));
    assert!(!receiver_operation_renews(
        ReceiverClaim {
            epoch: 3,
            ..extending
        },
        pinned
    ));
    let different_boot = ReceiverClaim {
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime",
            boot: "other-boot",
            home: "home",
        }),
        ..extending
    };
    assert!(!receiver_operation_renews(different_boot, pinned));
    let mut foreign = renewed.clone();
    foreign.op_fence += 1;
    assert!(!receiver_operation_renews(
        ReceiverClaim {
            lease: &foreign,
            ..extending
        },
        pinned
    ));
}

#[test]
fn receiver_expiry_uses_the_budget_only_while_executing() {
    use OpExecPhase::{Executing, FencingRollback};
    assert_eq!(
        receiver_operation_expiry(Executing, 120, 100, 99),
        Some(100)
    );
    assert_eq!(receiver_operation_expiry(Executing, 120, 100, 100), None);
    assert_eq!(
        receiver_operation_expiry(Executing, 120, 150, 119),
        Some(120)
    );
    assert_eq!(
        receiver_operation_expiry(FencingRollback, 120, 100, 100),
        Some(120)
    );
    assert_eq!(
        receiver_operation_expiry(FencingRollback, 120, 100, 120),
        None
    );
}
