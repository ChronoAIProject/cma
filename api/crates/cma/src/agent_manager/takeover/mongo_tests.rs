use crate::agent_manager::{
    shard_router::DispatchRouting,
    takeover::{
        DurableSandboxReceiverCustody, MongoOperationGrant, SandboxEpochReceiver,
        SandboxOperationAuthority,
    },
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, QuiescenceTarget};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::{ImageUpdateEffect, ImageUpdatePermit};
use layer2_core::{
    agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
    },
    sandbox::store::SandboxStoreError,
};
use layer3_adapter::{
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxTransportOwner, SANDBOX_RECEIVER_LEASE_MS,
    },
    RetainedStartupPolicyPredecessor, RuntimeHandle, RuntimeTransitionPermit,
};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::time::Instant;

struct ExactReceiver {
    challenges: AtomicUsize,
    handle: RuntimeHandle,
    owner: SandboxTransportOwner,
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for ExactReceiver {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        _startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        self.challenges.fetch_add(1, Ordering::Relaxed);
        assert_eq!(handle, &self.handle);
        assert_eq!(owner, &self.owner);
        Ok(SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: "image-update-fixture".into(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        })
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        assert_eq!(handle, &self.handle);
        assert_eq!(confirmation.owner, self.owner);
        assert_eq!(confirmation.nonce, "image-update-fixture");
        Ok(SandboxOwnerAcknowledgement {
            owner: confirmation.owner.clone(),
        })
    }
}

fn routing(member: &str) -> DispatchRouting {
    let (router, routing) = DispatchRouting::standalone(member.into());
    let now = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: member.into(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://manager.invalid".into(),
                        expires_at_ms: 60_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 10,
                    }],
                },
                sample_started_at: now,
                valid_until: now + Duration::from_secs(60),
            }),
            now,
        )
        .unwrap();
    routing
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn admitted_image_update_confirms_the_original_receiver_under_the_exact_attempt() {
    use layer3_adapter::{owner_protocol::OWNER_PROTOCOL_VERSION, wire::v4::RuntimeIdentity};
    let (client, name, store) = database().await;
    let target_image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (original, ctx) = store.seed_active_image_update_fixture(&target_image).await;
    let QuiescenceTarget::Allocation {
        allocation_id,
        claim: Some(_),
        controller: None,
    } = &ctx.quiescence_target
    else {
        panic!("expected B4 allocation authority")
    };
    assert_eq!(allocation_id, original.id.as_str());
    let binding = original.runtime.as_ref().unwrap();
    let generation = binding.provision_generation.unwrap();
    assert!(generation < ctx.runtime_generation);
    let home = original
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let home_identity = home.identity().unwrap();
    let receiver = Arc::new(ExactReceiver {
        challenges: AtomicUsize::new(0),
        handle: RuntimeHandle::new(&binding.runtime_id),
        owner: SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: RuntimeIdentity {
                sandbox_id: original.id.to_string(),
                generation,
                boot_id: binding.boot_id.clone().unwrap(),
                home_identity: home_identity.clone(),
            },
            instance_id: ctx.lease.owner_member.clone(),
            epoch: ctx.owner_epoch,
        },
    });
    let routing = routing(&ctx.lease.owner_member);
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let store = Arc::new(store);
    let custody = DurableSandboxReceiverCustody::new(
        Arc::new(MongoOperationGrant {
            store: store.clone(),
            routing,
        }),
        receiver.clone(),
    );

    let Some(SandboxOperationAuthority::Receiver(proof)) =
        custody.confirm_operation(&scope, &ctx).await.unwrap()
    else {
        panic!("the admitted Op 8 must confirm its original live receiver");
    };
    assert_eq!(proof.handle, receiver.handle);
    assert_eq!(proof.acknowledgement.owner, receiver.owner);
    assert!(Instant::now() < proof.valid_until);

    let mut stale_attempt = ctx.clone();
    stale_attempt.attempt += 1;
    assert!(custody
        .confirm_operation(&scope, &stale_attempt)
        .await
        .unwrap()
        .is_none());
    assert_eq!(receiver.challenges.load(Ordering::Relaxed), 1);

    // Reserving the next launch does not authorize another send to the old boot.
    let uid = home
        .receipt
        .native_authority
        .as_ref()
        .unwrap()
        .sandbox_uid
        .clone();
    let effect = ImageUpdateEffect::StartTarget;
    let permit = ImageUpdatePermit {
        transition: RuntimeTransitionPermit {
            runtime: receiver.handle.clone(),
            generation,
            controller_uid: uid.clone(),
            resource_version: "fixture-provider-version".into(),
            operation_id: ctx
                .keys()
                .supervisor_operation_key(effect.key())
                .to_string(),
            action: effect.action(),
        },
        predecessor: Some(RetainedStartupPolicyPredecessor {
            uid,
            resource_version: "fixture-provider-version".into(),
            request_sha256: "a".repeat(64),
            home_identity,
            image: binding.runtime_version.clone(),
            generation,
            journal_recovery: false,
        }),
    };
    assert_eq!(
        store
            .image_update_permit(&ctx, effect, Some(&permit))
            .await
            .unwrap(),
        Confirmed::Applied(Some(permit))
    );
    assert!(custody
        .confirm_operation(&scope, &ctx)
        .await
        .unwrap()
        .is_none());
    assert_eq!(receiver.challenges.load(Ordering::Relaxed), 1);
    client.database(&name).drop().await.unwrap();
}
