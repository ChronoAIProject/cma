use cma_operation_runner::fenced_timeout::receiver_authority_rules::*;
use cma_operation_runner::fenced_timeout::sandbox_dispatch_rules::AuthorityDecision::*;
use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};
use cma_operation_runner::receiver::WorkerReceiverAuthority;
use cma_runtime_wire::owner_protocol::OWNER_PROTOCOL_VERSION;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::placement::WorkScope;
use cma_types::SandboxId;

const HOME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn operation(kind: MajorOpKind, quiescence_target: QuiescenceTarget) -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(None, "operation".into(), kind, "member".into(), 1)
            .unwrap(),
        owner_epoch: 2,
        runtime_generation: 3,
        attempt: 0,
        quiescence_target,
    }
}

fn allocation() -> QuiescenceTarget {
    QuiescenceTarget::Allocation {
        allocation_id: "allocation".into(),
        claim: None,
        controller: None,
    }
}

#[test]
fn authority_is_bounded_to_the_exact_receiver_or_undispatched_provision() {
    let pause = operation(
        MajorOpKind::PauseSandbox,
        QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            home_identity: HOME.into(),
        },
    );
    let token = SandboxOwnerToken {
        protocol: OWNER_PROTOCOL_VERSION,
        member: "member",
        epoch: 2,
        sandbox: "sandbox",
        generation: 3,
        boot: "boot",
        home: HOME,
    };
    let receiver = |token, handle| {
        SandboxAuthorityObservation::Receiver(WorkerReceiverAuthority { token, handle })
    };
    assert_eq!(
        sandbox_authority(&pause, receiver(token, "runtime"), None),
        Observe
    );
    assert_eq!(
        sandbox_authority(&pause, receiver(token, "runtime"), Some(0)),
        Refuse
    );
    assert_eq!(
        sandbox_authority(&pause, receiver(token, "runtime"), Some(1)),
        Authorize
    );
    assert_eq!(sandbox_authority(&pause, receiver(token, ""), None), Refuse);
    assert_eq!(
        sandbox_authority(&pause, receiver(token, "foreign"), None),
        Observe
    );
    assert_eq!(
        sandbox_authority(&pause, receiver(token, "foreign"), Some(1)),
        Refuse
    );
    for (changed, before, after) in [
        (
            SandboxOwnerToken {
                protocol: 0,
                ..token
            },
            Refuse,
            Refuse,
        ),
        (
            SandboxOwnerToken {
                member: "foreign",
                ..token
            },
            Refuse,
            Refuse,
        ),
        (SandboxOwnerToken { epoch: 1, ..token }, Refuse, Refuse),
        (
            SandboxOwnerToken {
                sandbox: "foreign",
                ..token
            },
            Refuse,
            Refuse,
        ),
        (
            SandboxOwnerToken {
                generation: 4,
                ..token
            },
            Observe,
            Refuse,
        ),
        (
            SandboxOwnerToken {
                boot: "foreign",
                ..token
            },
            Observe,
            Refuse,
        ),
        (
            SandboxOwnerToken {
                home: "bad",
                ..token
            },
            Refuse,
            Refuse,
        ),
    ] {
        assert_eq!(
            sandbox_authority(&pause, receiver(changed, "runtime"), None),
            before
        );
        assert_eq!(
            sandbox_authority(&pause, receiver(changed, "runtime"), Some(1)),
            after
        );
    }
    let cold = operation(MajorOpKind::ProvisionSandbox, allocation());
    let undispatched = SandboxAuthorityObservation::UndispatchedCreate;
    assert_eq!(sandbox_authority(&cold, undispatched, None), Observe);
    assert_eq!(sandbox_authority(&cold, undispatched, Some(0)), Refuse);
    assert_eq!(sandbox_authority(&cold, undispatched, Some(1)), Authorize);
    assert_eq!(sandbox_authority(&pause, undispatched, None), Refuse);
    for claim in [true, false] {
        let provider = ProviderObjectVersion {
            uid: "uid".into(),
            resource_version: "version".into(),
        };
        let pinned = operation(
            MajorOpKind::ProvisionSandbox,
            QuiescenceTarget::Allocation {
                allocation_id: "allocation".into(),
                claim: claim.then_some(provider.clone()),
                controller: (!claim).then_some(provider),
            },
        );
        assert_eq!(sandbox_authority(&pinned, undispatched, None), Refuse);
    }
}

#[test]
fn scope_matches_the_claim_before_sampling_placement() {
    let claim = operation(MajorOpKind::ProvisionSandbox, allocation());
    let mut later = claim.clone();
    later.lease.lease_until_ms += 1;
    assert_eq!(scope_claim(&claim, &later, None), Observe);
    assert_eq!(scope_claim(&later, &claim, Some(true)), Authorize);
    assert_eq!(scope_claim(&claim, &later, Some(false)), Refuse);
    assert_eq!(scope_renewed_read(&claim, &later, None), Observe);
    assert_eq!(scope_renewed_read(&later, &claim, None), Refuse);
    assert_eq!(scope_renewed_read(&claim, &later, Some(true)), Authorize);
    assert_eq!(scope_renewed_read(&claim, &later, Some(false)), Refuse);
    for changed in [
        OperationContext {
            owner_epoch: 3,
            ..claim.clone()
        },
        OperationContext {
            attempt: 1,
            ..claim.clone()
        },
        OperationContext {
            resource: OperationResource::Agent("agent".into()),
            ..claim.clone()
        },
        OperationContext {
            runtime_generation: 4,
            ..claim.clone()
        },
        OperationContext {
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "foreign".into(),
                claim: None,
                controller: None,
            },
            ..claim.clone()
        },
    ] {
        assert_eq!(scope_claim(&claim, &changed, None), Refuse);
        assert_eq!(scope_renewed_read(&claim, &changed, Some(true)), Refuse);
    }
    assert!(scope_read_identity(true, &claim, "sandbox", "member"));
    assert!(!scope_read_identity(false, &claim, "sandbox", "member"));
    assert!(!scope_read_identity(true, &claim, "foreign", "member"));
    assert!(!scope_read_identity(true, &claim, "sandbox", "foreign"));
}

#[test]
fn epoch_drift_requires_binding_and_exact_receiver() {
    assert_eq!(scope_binding(2, 2, None), Authorize);
    assert_eq!(scope_binding(2, 2, Some(false)), Authorize);
    for observed in [1, 3] {
        assert_eq!(scope_binding(2, observed, None), Observe);
        assert_eq!(scope_binding(2, observed, Some(false)), Refuse);
        assert_eq!(scope_binding(2, observed, Some(true)), Authorize);
    }
    let exact = ReceiverBinding {
        handle: "runtime",
        sandbox: "sandbox",
        generation: 3,
        boot: "boot",
        home: HOME,
    };
    assert_eq!(scope_receiver_binding(exact, exact, None), Observe);
    assert_eq!(scope_receiver_binding(exact, exact, Some(false)), Refuse);
    assert_eq!(scope_receiver_binding(exact, exact, Some(true)), Authorize);
    for changed in [
        ReceiverBinding {
            handle: "different",
            ..exact
        },
        ReceiverBinding {
            sandbox: "different",
            ..exact
        },
        ReceiverBinding {
            generation: 2,
            ..exact
        },
        ReceiverBinding {
            boot: "different",
            ..exact
        },
        ReceiverBinding {
            home: "different",
            ..exact
        },
    ] {
        assert_eq!(scope_receiver_binding(exact, changed, None), Refuse);
        assert_eq!(scope_receiver_binding(exact, changed, Some(true)), Refuse);
    }
}

#[test]
fn placement_needs_the_lease_member_and_canonical_bucket() {
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[2, 4],
        placement_revision: 12,
    };
    assert!(scope_assigns_shard(&scope, "member", 4, 4));
    assert!(!scope_assigns_shard(&scope, "member", 2, 4));
    assert!(!scope_assigns_shard(&scope, "foreign", 4, 4));
    assert!(!scope_assigns_shard(&scope, "member", 3, 3));
}

#[test]
fn entry_preserves_the_witness_and_nested_completion() {
    assert_eq!(scope_entry(0, Some("witness")), None);
    assert_eq!(scope_entry(1, Some("witness")), Some(Some("witness")));
    assert_eq!(scope_entry(1, None), Some(None));
    assert_eq!(
        scope_completion::<u8>(None),
        ScopeCompletion::PlacementEnded
    );
    assert_eq!(
        scope_completion::<u8>(Some(None)),
        ScopeCompletion::Complete(None)
    );
    assert_eq!(
        scope_completion(Some(Some(7u8))),
        ScopeCompletion::Complete(Some(7))
    );
}
