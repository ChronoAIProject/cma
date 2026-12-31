use cma_sandbox_domain::lease::ActiveOpLease;
use cma_sandbox_ops::sandbox_operation_renewal::{current, track, wait_for_custody_loss};
use cma_sandbox_ops::sandbox_operation_renewal_rules::matching_watch_lease;

#[test]
fn watch_retains_the_raw_origin_and_takes_the_confirmed_expiry() {
    let original: ActiveOpLease = serde_json::from_value(serde_json::json!({
        "op_id": "operation",
        "op_kind": "revive_sandbox",
        "op_fence": 7,
        "owner_member": "owner",
        "lease_until_ms": 3000,
        "deadline_at_ms": 5000,
        "phase": "executing",
    }))
    .unwrap();
    let mut confirmed = original.clone();
    for expires in [1_000, 3_000, 4_000] {
        confirmed.lease_until_ms = expires;
        assert_eq!(
            matching_watch_lease(&original, &confirmed),
            Some(confirmed.clone())
        );
    }

    let mut serialized = serde_json::to_value(&confirmed).unwrap();
    serialized["admitted_fence"] = 7.into();
    let explicit_origin: ActiveOpLease = serde_json::from_value(serialized).unwrap();
    assert_eq!(
        explicit_origin.originating_fence(),
        original.originating_fence()
    );
    assert_eq!(matching_watch_lease(&original, &explicit_origin), None);
    confirmed.op_id = "different-operation".into();
    assert_eq!(matching_watch_lease(&original, &confirmed), None);
}

#[tokio::test(start_paused = true)]
async fn renewal_keeps_exact_confirmed_expiry_and_clock_order() {
    use cma_operation_runner::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use cma_sandbox_domain::lease::MajorOpKind;
    use layer2_core::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };
    use layer2_core::{sandbox::SandboxStatus, SandboxId};
    use std::sync::Arc;

    let coordinator = OwnershipCoordinator::register(
        Arc::new(MemoryOwnershipStore::default()),
        Member {
            instance_id: "renewal-member".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
    )
    .await
    .unwrap();
    let original = OperationContext {
        sandbox_id: SandboxId("renewal-sandbox".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "original".into(),
            MajorOpKind::ReviveSandbox,
            "renewal-member".into(),
            1_000,
        )
        .unwrap(),
        owner_epoch: 7,
        runtime_generation: 3,
        attempt: 2,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "fixture".into(),
            claim: None,
            controller: None,
        },
    };
    assert_eq!(
        current(None, &original, None, &|| panic!("no renewal clock")),
        Some(original.clone()),
    );
    let mut confirmed = original.clone();
    confirmed.lease.lease_until_ms -= 1;
    let tracking = track(&coordinator, &confirmed, SandboxStatus::Reviving).unwrap();
    let expiry = confirmed.lease.lease_until_ms;
    assert_eq!(
        current(Some(&coordinator), &original, Some(&tracking), &|| expiry
            - 1),
        Some(confirmed),
    );
    assert_eq!(
        current(Some(&coordinator), &original, Some(&tracking), &|| expiry),
        None
    );
    let mut foreign = original.clone();
    foreign.lease.op_id = "other".into();
    assert_eq!(
        current(Some(&coordinator), &foreign, Some(&tracking), &|| panic!(
            "foreign lease clock"
        )),
        None,
    );
    wait_for_custody_loss(Some(&tracking), &|| expiry).await;
}
