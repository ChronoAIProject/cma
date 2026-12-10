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

#[path = "test_home.rs"]
pub(super) mod home;
#[path = "revive_tests.rs"]
mod revive;

const ORIGINAL_BOOT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const REPLACEMENT_BOOT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[derive(Default)]
struct Fixture {
    parent: Option<Sandbox>,
    image_update_original: Option<RuntimeBinding>,
    replacement_boot: Option<&'static str>,
    undispatched_until: Option<Instant>,
    replace_after_ack: bool,
    fail_active_epoch_read: bool,
    admitted: Option<OperationContext>,
    calls: Mutex<Vec<&'static str>>,
    acknowledged: Mutex<Option<(RuntimeHandle, SandboxOwnerAcknowledgement)>>,
}

#[async_trait::async_trait]
impl ReceiverGrantStore for Fixture {
    async fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        self.calls.lock().unwrap().push("committed");
        let ctx = match request {
            CustodyRequest::Active {
                sandbox,
                observed_epoch,
                ..
            } => {
                return Ok(ReceiverTarget::active(
                    sandbox,
                    scope.member_instance_id,
                    observed_epoch,
                )
                .map(|target| ReceiverGrant {
                    target,
                    write_fence: 1,
                    until: Instant::now() + Duration::from_secs(4),
                }));
            }
            CustodyRequest::Operation(ctx) => ctx,
        };
        let target = self.parent.as_ref().and_then(|parent| {
            if let Some(original) = &self.image_update_original {
                ReceiverTarget::image_update_original(ctx, parent, original, ctx.runtime_generation)
            } else {
                ReceiverTarget::allocated_operation(ctx, parent)
            }
        });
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

    async fn active_receiver_epoch(&self, _: &Sandbox) -> Result<u64, SandboxStoreError> {
        self.calls.lock().unwrap().push("active_epoch");
        if self.fail_active_epoch_read {
            return Err(SandboxStoreError::Unavailable("epoch read failed".into()));
        }
        Ok(2)
    }

    async fn admitted_operation(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        self.calls.lock().unwrap().push("admitted");
        Ok(self
            .admitted
            .clone()
            .filter(|ctx| ctx.sandbox_id == sandbox.id))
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
        Ok(SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: "fixture-challenge".into(),
            nonce_valid_for_ms: layer3_adapter::owner_protocol::SANDBOX_OWNER_CHALLENGE_TTL_MS,
        })
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        self.calls.lock().unwrap().push("acknowledged");
        assert_eq!(confirmation.nonce, "fixture-challenge");
        let mut owner = confirmation.owner.clone();
        if let Some(boot) = self.replacement_boot {
            owner.runtime.boot_id = boot.into();
        }
        let acknowledgement = SandboxOwnerAcknowledgement { owner };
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
    let home = home::native_home(&parent.id);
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
        boot_id: Some(ORIGINAL_BOOT.into()),
        provision_generation: Some(ctx.runtime_generation),
        bound_at: parent.created_at.clone(),
    });
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));
    parent.validate().unwrap();
    (ctx, parent)
}

#[test]
fn cold_native_receiver_uses_the_bound_boot_without_rewriting_the_allocation() {
    let (_, mut parent) = prepared();
    let mut ctx = operation(parent.id.clone(), MajorOpKind::ProvisionSandbox, None);
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));
    let binding = parent.runtime.as_mut().unwrap();
    binding.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    let target = ReceiverTarget::cold_native_create(&ctx, &parent).unwrap();
    assert_eq!(target.handle.as_str(), "agent-sandbox:member:sandbox-uid");
    assert_eq!(target.runtime.boot_id, ORIGINAL_BOOT);
    assert_eq!(target.runtime.generation, ctx.runtime_generation);
    assert!(ReceiverTarget::allocated_operation(&ctx, &parent).is_none());

    parent.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:member:another-uid".into();
    assert!(ReceiverTarget::cold_native_create(&ctx, &parent).is_none());
    parent.runtime.as_mut().unwrap().runtime_id = target.handle.0;
    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(ReceiverTarget::cold_native_create(&ctx, &parent).is_none());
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
    let Some(SandboxOperationAuthority::Receiver(proof)) = confirm(&port, &ctx).await else {
        panic!("expected confirmed ownership of the prepared receiver")
    };
    assert_eq!(
        (proof.handle, proof.acknowledgement.clone()),
        port.acknowledged.lock().unwrap().take().unwrap(),
    );
    assert_eq!(proof.acknowledgement.owner.runtime.boot_id, ORIGINAL_BOOT);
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

fn image_update_parent() -> (OperationContext, Sandbox, RuntimeBinding) {
    let (mut ctx, mut parent) = prepared();
    parent.status = SandboxStatus::Rotating;
    let original = parent.runtime.as_ref().unwrap().clone();
    let QuiescenceTarget::Allocation { allocation_id, .. } = &mut ctx.quiescence_target else {
        panic!("expected an allocation")
    };
    *allocation_id = parent.id.to_string();
    ctx.runtime_generation = 2;
    ctx.lease = ActiveOpLease::successor(
        Some(&ctx.lease),
        "image-update".into(),
        MajorOpKind::UpdateSandboxImage,
        "manager".into(),
        0,
    )
    .unwrap();
    parent.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
    parent.lifecycle.rollback_image = Some(original.runtime_version.clone());
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));
    parent.validate().unwrap();
    (ctx, parent, original)
}

#[tokio::test(start_paused = true)]
async fn image_update_qualifies_only_the_admitted_original_boot() {
    let (ctx, mut parent, original) = image_update_parent();
    let port = Arc::new(Fixture {
        parent: Some(parent.clone()),
        image_update_original: Some(original.clone()),
        ..Fixture::default()
    });
    let Some(SandboxOperationAuthority::Receiver(proof)) = confirm(&port, &ctx).await else {
        panic!("expected authority for the admitted original receiver");
    };
    assert_eq!(proof.handle.as_str(), original.runtime_id);
    assert_eq!(proof.acknowledgement.owner.runtime.generation, 1);
    assert_eq!(proof.acknowledgement.owner.runtime.boot_id, ORIGINAL_BOOT);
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

    let port = Arc::new(Fixture {
        parent: Some(parent.clone()),
        image_update_original: Some(original.clone()),
        replacement_boot: Some(REPLACEMENT_BOOT),
        ..Fixture::default()
    });
    assert!(confirm(&port, &ctx).await.is_none());
    assert_eq!(
        *port.calls.lock().unwrap(),
        ["committed", "challenge", "readback", "acknowledged"]
    );

    let binding = parent.runtime.as_mut().unwrap();
    binding.boot_id = Some(REPLACEMENT_BOOT.into());
    binding.provision_generation = Some(ctx.runtime_generation);
    let port = Arc::new(Fixture {
        parent: Some(parent),
        image_update_original: Some(original),
        ..Fixture::default()
    });
    assert!(confirm(&port, &ctx).await.is_none());
    assert_eq!(*port.calls.lock().unwrap(), ["committed"]);
}

#[test]
fn image_update_replacement_requires_the_matching_leg_and_a_fresh_boot() {
    let (ctx, mut parent, original) = image_update_parent();
    let source =
        ReceiverTarget::image_update_original(&ctx, &parent, &original, ctx.runtime_generation)
            .unwrap();
    let replacement_target = |ctx: &OperationContext, parent: &Sandbox, runtime| {
        ReceiverTarget::image_update_replacement(
            ctx,
            parent,
            &original,
            ctx.runtime_generation,
            original.runtime_id.clone(),
            runtime,
        )
    };
    let mut replacement = source.runtime;
    replacement.generation = ctx.runtime_generation;
    assert!(replacement_target(&ctx, &parent, replacement.clone()).is_none());
    replacement.boot_id = REPLACEMENT_BOOT.into();
    let executing = replacement_target(&ctx, &parent, replacement.clone()).unwrap();
    assert_eq!(executing.runtime, replacement);
    let mut foreign_home = replacement.clone();
    foreign_home.home_identity = "other-home".into();
    assert!(replacement_target(&ctx, &parent, foreign_home).is_none());

    let mut rollback = ctx.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    parent.hydrate_operation_lease(Some(rollback.lease.clone()));
    assert!(replacement_target(&rollback, &parent, replacement.clone()).is_none());
    replacement.generation += 1;
    let anchor = replacement_target(&rollback, &parent, replacement.clone()).unwrap();
    assert_eq!(anchor.runtime, replacement);

    parent.lifecycle.suspended_runtime = parent.runtime.take().map(Box::new);
    assert!(replacement_target(&rollback, &parent, replacement).is_none());
}

#[tokio::test(start_paused = true)]
async fn provisioning_workspace_receiver_is_the_admitted_create_owner() {
    let (ctx, parent) = prepared();
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(ctx.sandbox_id.as_str())],
        placement_revision: 1,
    };
    let port = Arc::new(Fixture {
        parent: Some(parent.clone()),
        admitted: Some(ctx.clone()),
        ..Fixture::default()
    });
    let confirmed = DurableSandboxReceiverCustody::new(port.clone(), port.clone())
        .confirm_workspace_receiver(&scope, &parent)
        .await
        .unwrap()
        .expect("the Create operation's acknowledged receiver");
    // The profile Workspace presents the owner `bootstrap` confirmed.
    assert_eq!(confirmed.handle.as_str(), "prepared-runtime");
    assert_eq!(confirmed.acknowledgement.owner.epoch, ctx.owner_epoch);
    assert_eq!(
        confirmed.acknowledgement.owner.instance_id,
        ctx.lease.owner_member
    );
    assert_eq!(
        (confirmed.handle, confirmed.acknowledgement),
        port.acknowledged.lock().unwrap().take().unwrap()
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "admitted",
            "committed",
            "challenge",
            "readback",
            "acknowledged",
            "readback"
        ]
    );

    // Without an admitted Create operation there is no receiver to present.
    let unadmitted = Arc::new(Fixture {
        parent: Some(parent.clone()),
        ..Fixture::default()
    });
    assert!(
        DurableSandboxReceiverCustody::new(unadmitted.clone(), unadmitted.clone())
            .confirm_workspace_receiver(&scope, &parent)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(*unadmitted.calls.lock().unwrap(), ["admitted"]);
}

#[tokio::test]
async fn provisioning_workspace_receiver_is_only_the_pinned_create_operation() {
    let (ctx, parent) = prepared();
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(ctx.sandbox_id.as_str())],
        placement_revision: 1,
    };
    let scope = &scope;
    let confirm = |parent: Sandbox, admitted: OperationContext| async move {
        let port = Arc::new(Fixture {
            parent: Some(parent.clone()),
            admitted: Some(admitted),
            ..Fixture::default()
        });
        let confirmed = DurableSandboxReceiverCustody::new(port.clone(), port.clone())
            .confirm_workspace_receiver(scope, &parent)
            .await
            .unwrap();
        let calls = port.calls.lock().unwrap().clone();
        (confirmed.is_some(), calls)
    };

    // A successor operation read back for this Sandbox never lends its owner,
    // nor does the pinned operation under another fence, phase or member.
    let mut successor = ctx.clone();
    successor.lease.op_id = "successor-operation".into();
    successor.lease.op_kind = MajorOpKind::ReviveSandbox;
    let mut refenced = ctx.clone();
    refenced.lease.op_fence += 1;
    let mut rolling_back = ctx.clone();
    rolling_back.lease.phase = OpExecPhase::FencingRollback;
    let mut foreign = ctx.clone();
    foreign.lease.owner_member = "another-member".into();
    for admitted in [successor, refenced, rolling_back, foreign] {
        assert_eq!(
            confirm(parent.clone(), admitted).await,
            (false, vec!["admitted"])
        );
    }

    // A parent whose pinned operation is no longer the executing Create
    // operation has no Workspace receiver to confirm.
    for (kind, phase) in [
        (MajorOpKind::ReviveSandbox, OpExecPhase::Executing),
        (ctx.lease.op_kind, OpExecPhase::FencingRollback),
    ] {
        let mut pinned = parent.clone();
        let mut lease = ctx.lease.clone();
        lease.op_kind = kind;
        lease.phase = phase;
        pinned.hydrate_operation_lease(Some(lease));
        assert_eq!(confirm(pinned, ctx.clone()).await, (false, Vec::new()));
    }

    // The exact pinned Create operation confirms its receiver.
    assert!(confirm(parent.clone(), ctx.clone()).await.0);
}

#[test]
fn renewed_operation_context_matches_forward_lease_extension_only() {
    let original = OperationContext {
        sandbox_id: SandboxId("sbx-renewed-operation".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "op-renewed".into(),
            MajorOpKind::ClaimPreparedSandbox,
            "member-a".into(),
            10_000,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "alloc-1".into(),
            claim: None,
            controller: None,
        },
    };
    assert!(mongo::renews_operation(&original, &original));

    let mut extended = original.clone();
    extended.lease = original.lease.renew(12_000).unwrap();
    assert!(mongo::renews_operation(&extended, &original));

    // A displaced-release backward expiry must not pass as a renewal.
    let mut expired = original.clone();
    expired.lease.lease_until_ms = 9_000;
    assert!(!mongo::renews_operation(&expired, &original));

    // Changing custody epoch, attempt, or phase invalidates the match.
    let mut bumped_epoch = extended.clone();
    bumped_epoch.owner_epoch = 2;
    assert!(!mongo::renews_operation(&bumped_epoch, &original));

    let mut bumped_attempt = extended.clone();
    bumped_attempt.attempt = 1;
    assert!(!mongo::renews_operation(&bumped_attempt, &original));

    let mut rollback = extended;
    rollback.lease.phase = OpExecPhase::FencingRollback;
    assert!(!mongo::renews_operation(&rollback, &original));
}

#[tokio::test(start_paused = true)]
async fn same_boot_and_member_reuse_the_installed_epoch_after_a_slow_effect() {
    let (ctx, parent) = prepared();
    let port = Arc::new(Fixture {
        parent: Some(parent),
        ..Fixture::default()
    });
    let custody = DurableSandboxReceiverCustody::new(port.clone(), port.clone());
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(ctx.sandbox_id.as_str())],
        placement_revision: 1,
    };
    for _ in 0..2 {
        let Some(SandboxOperationAuthority::Receiver(owner)) =
            custody.confirm_operation(&scope, &ctx).await.unwrap()
        else {
            panic!("missing confirmed owner");
        };
        let result = owner
            .send(&owner.handle, async {
                tokio::time::sleep(Duration::from_secs(31)).await;
                ctx.owner_epoch
            })
            .await;
        assert_eq!(result, Some(ctx.owner_epoch));
    }
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "committed",
            "challenge",
            "readback",
            "acknowledged",
            "readback",
            "committed"
        ]
    );
}

#[tokio::test]
async fn active_epoch_read_failure_stops_before_reservation_and_readback_loss_keeps_ack_uninstalled(
) {
    let (ctx, mut parent) = prepared();
    parent.status = SandboxStatus::Active;
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(ctx.sandbox_id.as_str())],
        placement_revision: 1,
    };
    let port = Arc::new(Fixture {
        fail_active_epoch_read: true,
        ..Default::default()
    });
    let custody = DurableSandboxReceiverCustody::new(port.clone(), port.clone());
    assert!(
        matches!(custody.confirm_workspace_receiver(&scope, &parent).await,
        Err(SandboxStoreError::Unavailable(message)) if message == "epoch read failed")
    );
    assert_eq!(*port.calls.lock().unwrap(), ["active_epoch"]);

    let port = Arc::new(Fixture {
        replace_after_ack: true,
        ..Default::default()
    });
    let custody = DurableSandboxReceiverCustody::new(port.clone(), port.clone());
    assert!(custody
        .confirm_workspace_receiver(&scope, &parent)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "active_epoch",
            "committed",
            "challenge",
            "readback",
            "acknowledged",
            "readback"
        ]
    );
    assert!(custody
        .installed
        .get(&ctx.sandbox_id)
        .unwrap()
        .lock()
        .await
        .is_none());
}

#[tokio::test]
async fn refused_installation_suppresses_dispatch_and_requires_a_fresh_challenge() {
    let (ctx, parent) = prepared();
    let port = Arc::new(Fixture {
        parent: Some(parent),
        ..Default::default()
    });
    let custody = DurableSandboxReceiverCustody::new(port.clone(), port.clone());
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(ctx.sandbox_id.as_str())],
        placement_revision: 1,
    };
    let Some(SandboxOperationAuthority::Receiver(old)) =
        custody.confirm_operation(&scope, &ctx).await.unwrap()
    else {
        panic!("expected installed receiver")
    };
    old.refused
        .store(true, std::sync::atomic::Ordering::Release);
    let result: Option<()> = old
        .send(&old.handle, async {
            panic!("refused send emitted a dispatch witness")
        })
        .await;
    assert_eq!(result, None);
    port.calls.lock().unwrap().clear();
    let Some(SandboxOperationAuthority::Receiver(new)) =
        custody.confirm_operation(&scope, &ctx).await.unwrap()
    else {
        panic!("expected fresh confirmation")
    };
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
    assert_eq!(old.acknowledgement, new.acknowledgement);
    assert_eq!(new.send(&new.handle, async { 1 }).await, Some(1));
}

#[tokio::test]
async fn bootstrap_one_refuses_credential_delivery_before_epoch_reservation() {
    let (ctx, mut parent) = prepared();
    parent.status = SandboxStatus::Active;
    parent.lifecycle.home = Some(Box::new(home::native_home_with_bootstrap(&parent.id, "1")));
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(parent.id.as_str())],
        placement_revision: 1,
    };
    let port = Arc::new(Fixture::default());
    let custody = DurableSandboxReceiverCustody::new(port.clone(), port.clone());
    assert!(matches!(
        custody
            .confirm_active_credential_receiver(&scope, &parent, 2)
            .await,
        Err(SandboxStoreError::SandboxReceiverContractMismatch)
    ));
    assert!(port.calls.lock().unwrap().is_empty());
}
