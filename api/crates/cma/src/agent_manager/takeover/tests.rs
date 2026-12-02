use super::*;
use crate::sandbox::worker::fenced_timeout::{OperationResource, ProviderObjectVersion};
use layer2_core::{
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        RuntimeBinding, SandboxStatus,
    },
    DeterministicKeyTree,
};
use std::sync::Mutex;

#[derive(Default)]
struct Fixture {
    parent: Option<Sandbox>,
    undispatched_until: Option<Instant>,
    replace_after_ack: bool,
    calls: Mutex<Vec<&'static str>>,
    acknowledged: Mutex<Option<(RuntimeHandle, SandboxOwnerAcknowledgement)>>,
}

#[async_trait::async_trait]
impl ReceiverGrantStore for Fixture {
    async fn committed_grant(
        &self,
        _: &WorkScope<'_>,
        request: CustodyRequest<'_>,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        self.calls.lock().unwrap().push("committed");
        let CustodyRequest::Operation(ctx) = request else {
            panic!("expected an operation")
        };
        let target = self
            .parent
            .as_ref()
            .and_then(|parent| ReceiverTarget::allocated_operation(ctx, parent));
        Ok(target.map(|target| ReceiverGrant {
            target,
            write_fence: ctx.lease.op_fence,
            until: Instant::now() + Duration::from_secs(4),
        }))
    }

    async fn undispatched_create(
        &self,
        _: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.calls.lock().unwrap().push("undispatched");
        assert_eq!(ctx.lease.op_kind, MajorOpKind::ProvisionSandbox);
        assert_eq!(ctx.lease.phase, OpExecPhase::FencingRollback);
        Ok(self.undispatched_until)
    }

    async fn confirm_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.calls.lock().unwrap().push("readback");
        let replaced = self.replace_after_ack && self.acknowledged.lock().unwrap().is_some();
        Ok((!replaced).then_some(grant.until))
    }
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for Fixture {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        self.calls.lock().unwrap().push("challenge");
        assert_eq!(handle.as_str(), "prepared-runtime");
        assert_eq!(owner.runtime.boot_id, "prepared-boot");
        Ok(SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: "fixture-challenge".into(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        })
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        self.calls.lock().unwrap().push("acknowledged");
        assert_eq!(confirmation.nonce, "fixture-challenge");
        let acknowledgement = SandboxOwnerAcknowledgement {
            owner: confirmation.owner.clone(),
        };
        *self.acknowledged.lock().unwrap() = Some((handle.clone(), acknowledgement.clone()));
        Ok(acknowledgement)
    }
}

fn operation(
    id: SandboxId,
    kind: MajorOpKind,
    claim: Option<ProviderObjectVersion>,
) -> OperationContext {
    OperationContext {
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(id.as_str()),
            claim,
            controller: None,
        },
        sandbox_id: id,
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(None, "create".into(), kind, "manager".into(), 0).unwrap(),
        owner_epoch: 2,
        runtime_generation: 1,
        attempt: 0,
    }
}

fn prepared() -> (OperationContext, Sandbox) {
    let mut parent = crate::store::agent_access_fixtures::sandbox("prepared-takeover");
    parent.status = SandboxStatus::Provisioning;
    let home = native_home(&parent.id);
    let claim = home.native_pool.as_ref().unwrap().claim.as_ref().unwrap();
    let ctx = operation(
        parent.id.clone(),
        MajorOpKind::ClaimPreparedSandbox,
        Some(ProviderObjectVersion {
            uid: claim.uid.clone(),
            resource_version: claim.resource_version.clone(),
        }),
    );
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "prepared-runtime".into(),
        runtime_version: claim.request.pool.spec.image.uri.clone(),
        boot_id: Some("prepared-boot".into()),
        provision_generation: Some(ctx.runtime_generation),
        bound_at: parent.created_at.clone(),
    });
    parent.lifecycle.home = Some(Box::new(home));
    (ctx, parent)
}

async fn confirm(
    fixture: &Arc<Fixture>,
    ctx: &OperationContext,
) -> Option<SandboxOperationAuthority> {
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(ctx.sandbox_id.as_str())],
        placement_revision: 1,
    };
    DurableSandboxReceiverCustody::new(fixture.clone(), fixture.clone())
        .confirm_operation(&scope, ctx)
        .await
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn claim_backed_create_preserves_the_receiver_acknowledgement_after_readback() {
    let (ctx, parent) = prepared();
    let home_identity = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap()
        .identity()
        .unwrap();
    let port = Arc::new(Fixture {
        parent: Some(parent),
        ..Fixture::default()
    });
    let started = Instant::now();
    let Some(SandboxOperationAuthority::Receiver(proof)) = confirm(&port, &ctx).await else {
        panic!("expected confirmed ownership of the prepared receiver")
    };
    assert_eq!(
        (proof.handle, proof.acknowledgement.clone()),
        port.acknowledged.lock().unwrap().take().unwrap(),
    );
    assert_eq!(proof.acknowledgement.owner.epoch, ctx.owner_epoch);
    assert_eq!(
        proof.acknowledgement.owner.instance_id,
        ctx.lease.owner_member
    );
    assert_eq!(
        proof.acknowledgement.owner.runtime.home_identity,
        home_identity
    );
    assert_eq!(
        proof.valid_until,
        started + Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS)
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "committed",
            "challenge",
            "readback",
            "acknowledged",
            "readback"
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn changed_allocation_or_readback_keeps_create_on_hold() {
    let (ctx, mut parent) = prepared();
    let port = Arc::new(Fixture {
        parent: Some(parent.clone()),
        replace_after_ack: true,
        ..Fixture::default()
    });
    assert!(confirm(&port, &ctx).await.is_none());
    assert!(port.acknowledged.lock().unwrap().is_some());
    assert_eq!(port.calls.lock().unwrap().last(), Some(&"readback"));

    parent
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .native_pool
        .as_mut()
        .unwrap()
        .claim
        .as_mut()
        .unwrap()
        .resource_version = "changed-version".into();
    let port = Arc::new(Fixture {
        parent: Some(parent),
        ..Fixture::default()
    });
    assert!(confirm(&port, &ctx).await.is_none());
    assert_eq!(*port.calls.lock().unwrap(), ["committed"]);
}

#[tokio::test(start_paused = true)]
async fn unbound_cold_rollback_requires_a_live_undispatched_proof() {
    let mut ctx = operation(
        SandboxId("cold-rollback".into()),
        MajorOpKind::ProvisionSandbox,
        None,
    );
    ctx.lease.phase = OpExecPhase::FencingRollback;
    let until = Instant::now() + Duration::from_secs(2);
    let port = Arc::new(Fixture {
        undispatched_until: Some(until),
        ..Fixture::default()
    });
    assert!(matches!(
        confirm(&port, &ctx).await,
        Some(SandboxOperationAuthority::UndispatchedCreate { valid_until }) if valid_until == until
    ));
    assert_eq!(*port.calls.lock().unwrap(), ["undispatched"]);
    assert!(port.acknowledged.lock().unwrap().is_none());

    for undispatched_until in [None, Some(Instant::now())] {
        let port = Arc::new(Fixture {
            undispatched_until,
            ..Fixture::default()
        });
        assert!(confirm(&port, &ctx).await.is_none());
        assert_eq!(*port.calls.lock().unwrap(), ["undispatched", "committed"]);
    }
}

use layer2_core::sandbox::{SandboxHome, SandboxNativePool};

fn native_home(id: &layer2_core::SandboxId) -> SandboxHome {
    use layer3_adapter::agent_sandbox::*;
    use layer3_adapter::{
        HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage,
        RUNTIME_CONTRACT_LABEL,
    };
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "standard-rwo".into(),
        capacity_gib: 8,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let mut home = SandboxHome::reserve(id, policy.clone()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &["attachment-test", "default", "runtime"],
        )
        .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                image: RuntimeImage {
                    uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                    labels: std::collections::BTreeMap::from([
                        (RUNTIME_CONTRACT_LABEL.into(), "4".into()),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: 1000,
                memory_mib: 2048,
                home: policy,
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "pool".into(),
            uid: "pool-uid".into(),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: "a".repeat(64),
        },
        home: home.request.clone(),
        runtime_generation: 1,
    };
    let claim = NativePoolClaim {
        request: request.clone(),
        name: "claim".into(),
        uid: "claim-uid".into(),
        resource_version: "1".into(),
        sandbox_name: Some("member".into()),
    };
    home.native_pool = Some(Box::new(SandboxNativePool {
        request,
        claim: Some(claim.clone()),
        cleanup: None,
        cleaned: false,
    }));
    home.bind(HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin {
            claim,
            sandbox_uid: "sandbox-uid".into(),
            pvc_uid: "pvc-uid".into(),
        })),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-member".into(),
        storage_generation: "pvc-uid".into(),
    })
    .unwrap();
    home
}
