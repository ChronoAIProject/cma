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
    challenge_boot: Option<&'static str>,
    challenge_nonce: Option<&'static str>,
    grant_lifetime: Option<Duration>,
    undispatched_until: Option<Instant>,
    replace_after_ack: bool,
    before_ack_until: Option<Instant>,
    after_ack_until: Option<Instant>,
    startup_grant_until: Option<Instant>,
    committed_delay: Duration,
    proof_read_delay: Duration,
    post_ack_release: Option<tokio::sync::Notify>,
    admitted: Option<OperationContext>,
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
        if !self.committed_delay.is_zero() {
            tokio::time::sleep(self.committed_delay).await;
        }
        let CustodyRequest::Operation(ctx) = request else {
            panic!("expected an operation")
        };
        let target = self.parent.as_ref().and_then(|parent| {
            if let Some(original) = &self.image_update_original {
                ReceiverTarget::image_update_original(
                    ctx,
                    &TakeoverParent(parent),
                    original,
                    ctx.runtime_generation,
                )
            } else {
                ReceiverTarget::allocated_operation(ctx, &TakeoverParent(parent))
                    .or_else(|| ReceiverTarget::cold_native_create(ctx, &TakeoverParent(parent)))
            }
        });
        Ok(target.map(|target| ReceiverGrant {
            target,
            write_fence: ctx.lease.op_fence,
            until: self.startup_grant_until.unwrap_or_else(|| {
                Instant::now() + self.grant_lifetime.unwrap_or(Duration::from_secs(4))
            }),
        }))
    }

    async fn undispatched_create(
        &self,
        _: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.calls.lock().unwrap().push("undispatched");
        assert_eq!(ctx.lease.op_kind, MajorOpKind::ProvisionSandbox);
        if self.undispatched_until.is_some() {
            assert_eq!(ctx.lease.phase, OpExecPhase::FencingRollback);
        }
        Ok(self.undispatched_until)
    }

    async fn active_receiver_epoch(&self, _: &Sandbox) -> Result<u64, SandboxStoreError> {
        panic!("operation custody fixture does not read active receiver epochs")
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

    async fn renew_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'_>,
        _: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        panic!("operation custody fixture does not renew receiver grants")
    }

    async fn confirm_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.calls.lock().unwrap().push("readback");
        if !self.proof_read_delay.is_zero() {
            tokio::time::sleep(self.proof_read_delay).await;
        }
        let after_ack = self.acknowledged.lock().unwrap().is_some();
        if let Some(release) = self.post_ack_release.as_ref().filter(|_| after_ack) {
            release.notified().await;
        }
        let replaced = self.replace_after_ack && after_ack;
        let until = if after_ack {
            self.after_ack_until
        } else {
            self.before_ack_until
        };
        Ok((!replaced).then_some(until.unwrap_or(grant.until)))
    }
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for Fixture {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        self.calls.lock().unwrap().push("challenge");
        let binding = self.parent.as_ref().unwrap().runtime.as_ref().unwrap();
        assert_eq!(handle.as_str(), binding.runtime_id);
        let mut echoed_owner = owner.clone();
        if let Some(boot) = self.challenge_boot {
            echoed_owner.runtime.boot_id = boot.into();
        }
        let lease = if startup_receiver && self.startup_grant_until.is_some() {
            SandboxReceiverLease::Startup
        } else {
            SandboxReceiverLease::Standard
        };
        Ok(SandboxOwnerChallenge {
            owner: echoed_owner,
            nonce: self.challenge_nonce.unwrap_or("fixture-challenge").into(),
            valid_for_ms: lease.millis(),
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
fn only_executing_sandbox_operations_request_startup_receivers() {
    let (mut ctx, sandbox) = prepared();
    ctx.lease.phase = OpExecPhase::Executing;
    for kind in [
        MajorOpKind::ProvisionSandbox,
        MajorOpKind::ClaimPreparedSandbox,
        MajorOpKind::ReviveSandbox,
    ] {
        ctx.lease.op_kind = kind;
        assert!(CustodyRequest::Operation(&ctx).startup_eligible());
    }
    ctx.resource = OperationResource::Agent("agent".into());
    assert!(!CustodyRequest::Operation(&ctx).startup_eligible());
    ctx.resource = OperationResource::Sandbox;
    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(!CustodyRequest::Operation(&ctx).startup_eligible());
    ctx.lease.phase = OpExecPhase::Executing;
    ctx.lease.op_kind = MajorOpKind::RestartAgent;
    assert!(!CustodyRequest::Operation(&ctx).startup_eligible());
    assert!(!CustodyRequest::Active {
        sandbox: &sandbox,
        observed_epoch: 1,
        purpose: ActiveReceiverPurpose::CredentialDelivery,
    }
    .startup_eligible());
}

#[test]
fn cold_native_receiver_uses_the_bound_boot_without_rewriting_the_allocation() {
    let (_, mut parent) = prepared();
    let mut ctx = operation(parent.id.clone(), MajorOpKind::ProvisionSandbox, None);
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));
    let binding = parent.runtime.as_mut().unwrap();
    binding.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    let target = ReceiverTarget::cold_native_create(&ctx, &TakeoverParent(&parent)).unwrap();
    assert_eq!(target.handle.as_str(), "agent-sandbox:member:sandbox-uid");
    assert_eq!(target.runtime.boot_id, ORIGINAL_BOOT);
    assert_eq!(target.runtime.generation, ctx.runtime_generation);
    assert!(ReceiverTarget::allocated_operation(&ctx, &TakeoverParent(&parent)).is_none());

    let mut other = ctx.clone();
    other.sandbox_id = SandboxId("another-sandbox".into());
    assert!(ReceiverTarget::cold_native_create(&other, &TakeoverParent(&parent)).is_none());
    let mut advanced = ctx.clone();
    advanced.lease.lease_until_ms += 1;
    assert!(ReceiverTarget::cold_native_create(&advanced, &TakeoverParent(&parent)).is_none());

    parent.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:member:another-uid".into();
    assert!(ReceiverTarget::cold_native_create(&ctx, &TakeoverParent(&parent)).is_none());
    parent.runtime.as_mut().unwrap().runtime_id = target.handle.0;
    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(ReceiverTarget::cold_native_create(&ctx, &TakeoverParent(&parent)).is_none());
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
async fn missing_nonce_and_exact_grant_deadline_never_read_back_or_acknowledge() {
    let (ctx, parent) = prepared();
    let port = Arc::new(Fixture {
        parent: Some(parent.clone()),
        challenge_nonce: Some(""),
        ..Fixture::default()
    });
    assert!(confirm(&port, &ctx).await.is_none());
    assert_eq!(*port.calls.lock().unwrap(), ["committed", "challenge"]);
    assert!(port.acknowledged.lock().unwrap().is_none());

    let port = Arc::new(Fixture {
        parent: Some(parent.clone()),
        challenge_boot: Some(REPLACEMENT_BOOT),
        ..Fixture::default()
    });
    assert!(confirm(&port, &ctx).await.is_none());
    assert_eq!(*port.calls.lock().unwrap(), ["committed", "challenge"]);
    assert!(port.acknowledged.lock().unwrap().is_none());

    let port = Arc::new(Fixture {
        parent: Some(parent),
        grant_lifetime: Some(Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS)),
        ..Fixture::default()
    });
    assert!(confirm(&port, &ctx).await.is_none());
    assert_eq!(*port.calls.lock().unwrap(), ["committed", "challenge"]);
    assert!(port.acknowledged.lock().unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_grant_must_outlive_the_receiver_lease_at_both_readbacks() {
    let (ctx, parent) = prepared();
    let exact = Instant::now() + Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS);
    let before = Arc::new(Fixture {
        parent: Some(parent.clone()),
        before_ack_until: Some(exact),
        ..Fixture::default()
    });
    assert!(confirm(&before, &ctx).await.is_none());
    assert_eq!(
        *before.calls.lock().unwrap(),
        ["committed", "challenge", "readback"]
    );
    assert!(before.acknowledged.lock().unwrap().is_none());

    let after = Arc::new(Fixture {
        parent: Some(parent),
        after_ack_until: Some(exact),
        ..Fixture::default()
    });
    assert!(confirm(&after, &ctx).await.is_none());
    assert_eq!(
        *after.calls.lock().unwrap(),
        [
            "committed",
            "challenge",
            "readback",
            "acknowledged",
            "readback"
        ]
    );
    assert!(after.acknowledged.lock().unwrap().is_some());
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
fn image_update_original_requires_an_older_nonzero_binding_generation() {
    let (ctx, mut parent, original) = image_update_parent();
    let target =
        ReceiverTarget::image_update_original(&ctx, &TakeoverParent(&parent), &original, 2)
            .unwrap();
    assert_eq!(target.runtime.generation, 1);
    assert!(
        ReceiverTarget::image_update_original(&ctx, &TakeoverParent(&parent), &original, 3)
            .is_none()
    );

    for generation in [None, Some(0), Some(2), Some(3)] {
        let mut changed = original.clone();
        changed.provision_generation = generation;
        parent.runtime = Some(changed.clone());
        assert!(
            ReceiverTarget::image_update_original(&ctx, &TakeoverParent(&parent), &changed, 2)
                .is_none()
        );
    }
}

#[test]
fn image_update_rollback_refuses_a_generation_past_u64_max() {
    let (mut ctx, mut parent, original) = image_update_parent();
    let mut replacement =
        ReceiverTarget::image_update_original(&ctx, &TakeoverParent(&parent), &original, 2)
            .unwrap()
            .runtime;
    replacement.boot_id = REPLACEMENT_BOOT.into();
    replacement.generation = u64::MAX;
    ctx.runtime_generation = u64::MAX;
    let executing = ReceiverTarget::image_update_replacement(
        &ctx,
        &TakeoverParent(&parent),
        &original,
        u64::MAX,
        original.runtime_id.clone(),
        replacement.clone(),
    )
    .unwrap();
    assert_eq!(executing.runtime, replacement);

    ctx.lease.phase = OpExecPhase::FencingRollback;
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));
    assert!(ReceiverTarget::image_update_replacement(
        &ctx,
        &TakeoverParent(&parent),
        &original,
        u64::MAX,
        original.runtime_id.clone(),
        replacement,
    )
    .is_none());
}

#[test]
fn prepared_receiver_checks_the_retained_claim_generation_before_using_its_binding() {
    let (mut ctx, mut parent) = prepared();
    assert!(ReceiverTarget::allocated_operation(&ctx, &TakeoverParent(&parent)).is_some());

    // The runtime and the attempt agree, but the native Claim still belongs
    // to the generation originally prepared for this Home.
    ctx.runtime_generation += 1;
    parent.runtime.as_mut().unwrap().provision_generation = Some(ctx.runtime_generation);
    assert!(ReceiverTarget::allocated_operation(&ctx, &TakeoverParent(&parent)).is_none());
}

#[test]
fn allocated_receiver_requires_the_canonical_allocation_and_no_controller() {
    let (mut ctx, parent) = prepared();
    assert!(ReceiverTarget::allocated_operation(&ctx, &TakeoverParent(&parent)).is_some());
    let QuiescenceTarget::Allocation { controller, .. } = &mut ctx.quiescence_target else {
        panic!("fixture starts with an allocated receiver");
    };
    *controller = Some(ProviderObjectVersion {
        uid: "controller".into(),
        resource_version: "1".into(),
    });
    assert!(ReceiverTarget::allocated_operation(&ctx, &TakeoverParent(&parent)).is_none());
    let QuiescenceTarget::Allocation {
        controller,
        allocation_id,
        ..
    } = &mut ctx.quiescence_target
    else {
        unreachable!()
    };
    *controller = None;
    *allocation_id = "another-allocation".into();
    assert!(ReceiverTarget::allocated_operation(&ctx, &TakeoverParent(&parent)).is_none());
}

#[test]
fn active_receiver_requires_present_runtime_boot_and_numbered_binding() {
    let (_, mut parent) = prepared();
    parent.status = SandboxStatus::Active;
    let admitted = ReceiverTarget::active(&TakeoverParent(&parent), "member-a", 7).unwrap();
    assert_eq!(admitted.handle.as_str(), "prepared-runtime");
    assert_eq!(admitted.runtime.generation, 1);
    assert_eq!(admitted.runtime.boot_id, ORIGINAL_BOOT);
    assert_eq!(admitted.member, "member-a");
    assert_eq!(admitted.epoch, 7);
    let binding = parent.runtime.clone().unwrap();
    for invalid in [
        RuntimeBinding {
            provision_generation: None,
            ..binding.clone()
        },
        RuntimeBinding {
            provision_generation: Some(0),
            ..binding.clone()
        },
        RuntimeBinding {
            boot_id: None,
            ..binding.clone()
        },
        RuntimeBinding {
            boot_id: Some(String::new()),
            ..binding.clone()
        },
        RuntimeBinding {
            runtime_id: String::new(),
            ..binding
        },
    ] {
        parent.runtime = Some(invalid);
        assert!(ReceiverTarget::active(&TakeoverParent(&parent), "member-a", 7).is_none());
    }
}

#[test]
fn committed_receiver_grant_requires_the_exact_pinned_identity() {
    let (ctx, parent) = prepared();
    let target = ReceiverTarget::allocated_operation(&ctx, &TakeoverParent(&parent)).unwrap();
    let grant = |target, write_fence| ReceiverGrant {
        target,
        write_fence,
        until: Instant::now() + Duration::from_secs(4),
    };
    let request = CustodyRequest::Operation(&ctx);
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[],
        placement_revision: 1,
    };
    assert!(request.matches(&scope, &grant(target.clone(), ctx.lease.op_fence)));
    assert!(!request.matches(&scope, &grant(target.clone(), ctx.lease.op_fence + 1)));
    assert!(!request.matches(
        &WorkScope {
            member_instance_id: "other-member",
            ..scope
        },
        &grant(target.clone(), ctx.lease.op_fence),
    ));

    let refused = [
        ReceiverTarget {
            runtime: layer3_adapter::wire::v4::RuntimeIdentity {
                generation: target.runtime.generation + 1,
                ..target.runtime.clone()
            },
            ..target.clone()
        },
        ReceiverTarget {
            member: "another-member".into(),
            ..target.clone()
        },
        ReceiverTarget {
            epoch: target.epoch + 1,
            ..target.clone()
        },
        ReceiverTarget {
            runtime: layer3_adapter::wire::v4::RuntimeIdentity {
                sandbox_id: "another-sandbox".into(),
                ..target.runtime.clone()
            },
            ..target.clone()
        },
        ReceiverTarget {
            runtime: layer3_adapter::wire::v4::RuntimeIdentity {
                home_identity: String::new(),
                ..target.runtime.clone()
            },
            ..target
        },
    ];
    for target in refused {
        assert!(!request.matches(&scope, &grant(target, ctx.lease.op_fence)));
    }
}

#[test]
fn image_update_grant_keeps_the_original_generation_alongside_the_current_leg() {
    let (mut ctx, parent, original) = image_update_parent();
    let target =
        ReceiverTarget::image_update_original(&ctx, &TakeoverParent(&parent), &original, 2)
            .unwrap();
    let mut grant = ReceiverGrant {
        target,
        write_fence: ctx.lease.op_fence,
        until: Instant::now() + Duration::from_secs(4),
    };
    let member = ctx.lease.owner_member.clone();
    let scope = WorkScope {
        member_instance_id: &member,
        protocol: PROTOCOL_VERSION,
        buckets: &[],
        placement_revision: 1,
    };
    for (phase, admitted) in [
        (OpExecPhase::Executing, [1, 2]),
        (OpExecPhase::FencingRollback, [1, 3]),
    ] {
        ctx.lease.phase = phase;
        let request = CustodyRequest::Operation(&ctx);
        for generation in 0..=4 {
            grant.target.runtime.generation = generation;
            assert_eq!(
                request.matches(&scope, &grant),
                admitted.contains(&generation)
            );
        }
    }

    ctx.runtime_generation = u64::MAX;
    grant.target.runtime.generation = u64::MAX;
    assert!(!CustodyRequest::Operation(&ctx).matches(&scope, &grant));
    grant.target.runtime.generation = u64::MAX - 1;
    assert!(CustodyRequest::Operation(&ctx).matches(&scope, &grant));
}

#[test]
fn image_update_replacement_requires_the_matching_leg_and_a_fresh_boot() {
    let (ctx, mut parent, original) = image_update_parent();
    let source = ReceiverTarget::image_update_original(
        &ctx,
        &TakeoverParent(&parent),
        &original,
        ctx.runtime_generation,
    )
    .unwrap();
    let replacement_target = |ctx: &OperationContext, parent: &Sandbox, runtime| {
        ReceiverTarget::image_update_replacement(
            ctx,
            &TakeoverParent(parent),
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
    assert!(ReceiverTarget::image_update_replacement(
        &ctx,
        &TakeoverParent(&parent),
        &original,
        ctx.runtime_generation,
        "other-runtime".into(),
        replacement.clone(),
    )
    .is_none());
    let mut foreign_parent = replacement.clone();
    foreign_parent.sandbox_id = "other-sandbox".into();
    assert!(replacement_target(&ctx, &parent, foreign_parent).is_none());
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

#[test]
fn a_suspended_image_source_needs_the_valid_receipt_of_its_own_recovery() {
    use cma_operation_runner::receiver::targets::ReceiverTargetParent as _;
    use layer2_core::sandbox::{
        SandboxHomeRecovery, SandboxRotationIdentity, SandboxUnpublishedRecoveryProof,
        SandboxUnpublishedRecoveryQuiescence, SandboxUnpublishedRecoveryState,
    };
    use layer3_adapter::wire::v4::RuntimeIdentity;

    let (ctx, mut parent, original) = image_update_parent();
    let home = parent.lifecycle.home.as_ref().unwrap();
    let home_identity = home.attachment().unwrap().identity().unwrap();
    let source_generation = original.provision_generation.unwrap();
    parent.lifecycle.suspended_runtime = parent.runtime.take().map(Box::new);
    parent.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: home_identity.clone(),
        source_generation,
        resume_pause: None,
    }));
    let provider_plan = serde_json::json!({ "fixture": "no processes" });
    let provider_plan_sha256 =
        SandboxUnpublishedRecoveryProof::provider_plan_digest(&provider_plan).unwrap();
    let receipt = SandboxUnpublishedRecoveryQuiescence {
        operation_id: ctx.lease.op_id.clone(),
        runtime_id: original.runtime_id.clone(),
        runtime_generation: source_generation,
        home_identity: home_identity.clone(),
        boot_id: original.boot_id.clone(),
        provider_plan_sha256: provider_plan_sha256.clone(),
        runtime_process_absent: true,
        conversations: vec![],
        completed_at: parent.created_at.clone(),
    };
    let unsettled = SandboxUnpublishedRecoveryState {
        operation_id: ctx.lease.op_id.clone(),
        admitted_at: parent.created_at.clone(),
        identity: SandboxRotationIdentity::capture(&parent, &[]).unwrap(),
        reserved_predecessor: None,
        proof: Box::new(SandboxUnpublishedRecoveryProof {
            sandbox_id: parent.id.clone(),
            runtime_id: original.runtime_id.clone(),
            runtime_generation: source_generation,
            reserved_provision: None,
            observed_provision_generation: None,
            home_identity: home_identity.clone(),
            boot_id: original.boot_id.clone(),
            runtime_process_absent: true,
            requires_native_quiescence: true,
            provider_plan,
            provider_plan_sha256,
            conversations: vec![],
        }),
        quiescence: None,
    };
    let settled = SandboxUnpublishedRecoveryState {
        quiescence: Some(receipt.clone()),
        ..unsettled.clone()
    };
    let foreign = SandboxUnpublishedRecoveryState {
        quiescence: Some(SandboxUnpublishedRecoveryQuiescence {
            operation_id: "other-operation".into(),
            ..receipt
        }),
        ..unsettled.clone()
    };
    let replacement = RuntimeIdentity {
        sandbox_id: parent.id.to_string(),
        generation: ctx.runtime_generation,
        boot_id: REPLACEMENT_BOOT.into(),
        home_identity,
    };
    let observe = |recovery: Option<SandboxUnpublishedRecoveryState>| {
        let mut parent = parent.clone();
        parent.lifecycle.unpublished_recovery = recovery.map(Box::new);
        let port = TakeoverParent(&parent);
        let observed = port.validate_quiescent_recovery().map(|held| held.is_ok());
        let target = ReceiverTarget::image_update_replacement(
            &ctx,
            &port,
            &original,
            ctx.runtime_generation,
            original.runtime_id.clone(),
            replacement.clone(),
        );
        (observed, target.map(|target| target.runtime))
    };

    // No recovery, no receipt, the receipt of another operation, the exact receipt.
    assert_eq!(observe(None), (None, None));
    assert_eq!(observe(Some(unsettled)), (None, None));
    assert_eq!(observe(Some(foreign)), (Some(false), None));
    assert_eq!(
        observe(Some(settled)),
        (Some(true), Some(replacement.clone()))
    );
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
        .confirm_renewable_workspace_receiver(&scope, &parent)
        .await
        .unwrap()
        .expect("the Create operation's acknowledged receiver");
    let confirmed = confirmed.receiver();
    // The profile Workspace presents the owner `bootstrap` confirmed.
    assert_eq!(confirmed.handle.as_str(), "prepared-runtime");
    assert_eq!(confirmed.acknowledgement.owner.epoch, ctx.owner_epoch);
    assert_eq!(
        confirmed.acknowledgement.owner.instance_id,
        ctx.lease.owner_member
    );
    assert_eq!(
        (confirmed.handle.clone(), confirmed.acknowledgement.clone()),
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
            .confirm_renewable_workspace_receiver(&scope, &parent)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(*unadmitted.calls.lock().unwrap(), ["admitted"]);
}

#[tokio::test(start_paused = true)]
async fn provisioning_workspace_refreshes_before_opted_in_receiver_challenge() {
    let (ctx, parent) = prepared();
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(ctx.sandbox_id.as_str())],
        placement_revision: 1,
    };
    // Both offers use the observed grant without refreshing it.
    for (headroom_ms, expected) in [
        (3_999, SandboxReceiverLease::Standard),
        (4_000, SandboxReceiverLease::Startup),
    ] {
        let started = Instant::now();
        let port = Arc::new(Fixture {
            parent: Some(parent.clone()),
            admitted: Some(ctx.clone()),
            startup_grant_until: Some(started + Duration::from_millis(headroom_ms)),
            ..Fixture::default()
        });
        let confirmed = DurableSandboxReceiverCustody::new(port.clone(), port.clone())
            .confirm_renewable_workspace_receiver(&scope, &parent)
            .await
            .unwrap()
            .expect("the observed grant covers the selected receiver offer");
        let confirmed = confirmed.receiver();
        assert_eq!(confirmed.lease, expected);
        assert_eq!(
            confirmed.valid_until,
            started + Duration::from_millis(expected.millis()),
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
            ],
        );
    }
}

#[tokio::test(start_paused = true)]
async fn cold_create_with_slow_reads_confirms_the_standard_receiver() {
    let (_, mut parent) = prepared();
    let ctx = operation(parent.id.clone(), MajorOpKind::ProvisionSandbox, None);
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));
    parent.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:member:sandbox-uid".into();
    let started = Instant::now();
    let port = Arc::new(Fixture {
        parent: Some(parent),
        startup_grant_until: Some(started + Duration::from_secs(3)),
        committed_delay: Duration::from_millis(600),
        proof_read_delay: Duration::from_millis(400),
        ..Fixture::default()
    });
    let Some(SandboxOperationAuthority::Receiver(confirmed)) = confirm(&port, &ctx).await else {
        panic!("the ordinary receiver exchange fits its original acquisition budget");
    };
    assert_eq!(confirmed.lease, SandboxReceiverLease::Standard);
    assert_eq!(
        confirmed.valid_until,
        started + Duration::from_millis(1_600)
    );
    assert_eq!(started.elapsed(), Duration::from_millis(1_400));
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "undispatched",
            "committed",
            "challenge",
            "readback",
            "acknowledged",
            "readback"
        ],
    );
}

#[tokio::test(start_paused = true)]
async fn provisioning_workspace_startup_receiver_refuses_completion_at_the_acquisition_deadline() {
    let (ctx, parent) = prepared();
    let scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(ctx.sandbox_id.as_str())],
        placement_revision: 1,
    };
    for (elapsed_ms, accepted) in [(1_499, true), (1_500, false), (1_501, false)] {
        let started = Instant::now();
        let until = started + Duration::from_secs(5);
        let fixture = Arc::new(Fixture {
            parent: Some(parent.clone()),
            admitted: Some(ctx.clone()),
            startup_grant_until: Some(until),
            post_ack_release: Some(tokio::sync::Notify::new()),
            ..Fixture::default()
        });
        let custody = DurableSandboxReceiverCustody::new(fixture.clone(), fixture.clone());
        let confirmation = custody.confirm_renewable_workspace_receiver(&scope, &parent);
        tokio::pin!(confirmation);
        std::future::poll_fn(|cx| {
            assert!(confirmation.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        assert!(fixture.acknowledged.lock().unwrap().is_some());
        // Make the final grant read ready at the sampled time before polling
        // the timed acquisition again. Tokio polls the inner future first.
        tokio::time::advance(Duration::from_millis(elapsed_ms)).await;
        fixture.post_ack_release.as_ref().unwrap().notify_one();
        let confirmed = confirmation.await.unwrap();
        assert_eq!(started.elapsed(), Duration::from_millis(elapsed_ms));
        assert_eq!(
            confirmed.map(|grant| grant.receiver().lease),
            accepted.then_some(SandboxReceiverLease::Startup),
        );
        assert_eq!(
            *fixture.calls.lock().unwrap(),
            [
                "admitted",
                "committed",
                "challenge",
                "readback",
                "acknowledged",
                "readback"
            ]
        );
    }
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
            .confirm_renewable_workspace_receiver(scope, &parent)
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
    assert!(original.renews_receiver_operation(&original));

    let mut extended = original.clone();
    extended.lease = original.lease.renew(12_000).unwrap();
    assert!(extended.renews_receiver_operation(&original));

    // A displaced-release backward expiry must not pass as a renewal.
    let mut expired = original.clone();
    expired.lease.lease_until_ms = 9_000;
    assert!(!expired.renews_receiver_operation(&original));

    // Changing custody epoch, attempt, or phase invalidates the match.
    let mut bumped_epoch = extended.clone();
    bumped_epoch.owner_epoch = 2;
    assert!(!bumped_epoch.renews_receiver_operation(&original));

    let mut bumped_attempt = extended.clone();
    bumped_attempt.attempt = 1;
    assert!(!bumped_attempt.renews_receiver_operation(&original));

    let mut different_parent = extended.clone();
    different_parent.sandbox_id = SandboxId("sbx-other-operation".into());
    assert!(!different_parent.renews_receiver_operation(&original));

    let mut different_resource = extended.clone();
    different_resource.resource = OperationResource::Agent("agt-other-operation".into());
    assert!(!different_resource.renews_receiver_operation(&original));

    let mut bumped_generation = extended.clone();
    bumped_generation.runtime_generation += 1;
    assert!(!bumped_generation.renews_receiver_operation(&original));

    let mut different_target = extended.clone();
    different_target.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: "alloc-2".into(),
        claim: None,
        controller: None,
    };
    assert!(!different_target.renews_receiver_operation(&original));

    let mut rollback = extended;
    rollback.lease.phase = OpExecPhase::FencingRollback;
    assert!(!rollback.renews_receiver_operation(&original));
}
