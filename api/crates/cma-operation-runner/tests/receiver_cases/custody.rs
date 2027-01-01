//! Custody of one Sandbox receiver against a port that records every read.
use super::targets::home_attachment;
use cma_operation_runner::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate,
};
use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};
use cma_operation_runner::receiver::confirmation::{
    ReceiverConfirmationPort, ReceiverGrant, SandboxOperationAuthority,
};
use cma_operation_runner::receiver::custody::{
    confirm_active, confirm_operation,
    renewal::{confirm_renewable_workspace, renew, renew_operation, ReceiverRenewal, RenewableReceiver},
    request_matches, ActiveReceiverPurpose, CustodyRequest,
};
use cma_operation_runner::receiver::targets::{
    ReceiverParentRecord, ReceiverTarget, ReceiverTargetHome, ReceiverTargetParent,
};
use cma_operation_runner::shard_router::{DispatchRouting, ShardRouter};
use cma_runtime_wire::{
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxTransportOwner, SANDBOX_RECEIVER_LEASE_MS,
    },
    runtime::RuntimeHandle,
    wire::v4::RuntimeIdentity,
};
use layer3_adapter::{agent_sandbox::NativePoolClaim, HomeVolumeAttachment};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    ownership::PROTOCOL_VERSION,
    placement::WorkScope,
    runtime_binding::RuntimeBinding,
    status::SandboxStatus,
};
use cma_types::{sandbox_shard_id, SandboxId};
use std::{
    future::{pending, Future},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const BOOT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
/// A renewal validates the owner, so the Home has to be a real identity.
const HOME: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[derive(Clone)]
struct Record {
    id: SandboxId,
    status: SandboxStatus,
    lease: Option<ActiveOpLease>,
    binding: RuntimeBinding,
    attachment: HomeVolumeAttachment,
}

struct Borrowed<'a>(&'a Record);

impl ReceiverTargetParent for Borrowed<'_> {
    type ValidationError = ();

    fn record(&self) -> ReceiverParentRecord<'_> {
        ReceiverParentRecord {
            id: &self.0.id,
            owner: "owner",
            status: self.0.status,
            lease: self.0.lease.as_ref(),
            runtime: Some(&self.0.binding),
            suspended_runtime: None,
        }
    }

    fn home(&self) -> Option<impl ReceiverTargetHome + '_> {
        Some(self.0)
    }

    fn validate_quiescent_recovery(&self) -> Option<Result<(), ()>> {
        None
    }
}

impl ReceiverTargetHome for &Record {
    type ValidationError = ();

    fn validate(&self, _: &SandboxId) -> Result<(), ()> {
        Ok(())
    }

    fn attachment(&self) -> Option<HomeVolumeAttachment> {
        Some(self.attachment.clone())
    }

    fn has_native_reservation(&self) -> bool {
        false
    }

    fn retained_native_claim(&self) -> Option<&NativePoolClaim> {
        None
    }

    fn same_template_policy(&self, _: &NativePoolClaim, _: &NativePoolClaim) -> bool {
        false
    }
}

/// The Store and the Runtime as the driver sees them.
struct Port {
    undispatched: Option<Instant>,
    admitted: Option<OperationContext>,
    grant_until: Instant,
    stalled: bool,
    calls: Mutex<Vec<String>>,
}

impl Port {
    fn new() -> Self {
        Self {
            undispatched: None,
            admitted: None,
            grant_until: Instant::now() + Duration::from_secs(60),
            stalled: false,
            calls: Mutex::default(),
        }
    }

    fn call(&self, name: impl Into<String>) {
        self.calls.lock().unwrap().push(name.into());
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

impl<'r> ReceiverConfirmationPort<CustodyRequest<'r, Record>> for Port {
    type Error = &'static str;
    const STARTUP_REFRESH_MS: u64 = u64::MAX;

    fn sandbox_id<'a>(&self, request: &'a CustodyRequest<'r, Record>) -> &'a SandboxId {
        match request {
            CustodyRequest::Operation(ctx) => &ctx.sandbox_id,
            CustodyRequest::Active { sandbox, .. } => &sandbox.id,
        }
    }

    async fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'r, Record>,
    ) -> Result<Option<ReceiverGrant>, Self::Error> {
        let (target, write_fence) = match request {
            CustodyRequest::Operation(ctx) => {
                self.call("reserve operation");
                (operation_target(ctx), ctx.lease.op_fence)
            }
            CustodyRequest::Active {
                sandbox,
                observed_epoch,
                purpose,
            } => {
                self.call(format!("reserve {purpose:?} {observed_epoch}"));
                let member = scope.member_instance_id;
                let target = ReceiverTarget::active(&Borrowed(sandbox), member, observed_epoch + 1);
                (target.unwrap(), 5)
            }
        };
        Ok(Some(ReceiverGrant {
            target,
            write_fence,
            until: self.grant_until,
        }))
    }

    fn grant_matches(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'r, Record>,
        grant: &ReceiverGrant,
    ) -> bool {
        request_matches(request, scope, grant, Borrowed)
    }

    fn custody_timeout(&self) -> Self::Error {
        "deadline"
    }

    fn offer_conflict(&self) -> Self::Error {
        "conflict"
    }

    fn startup_eligible(&self, _: CustodyRequest<'r, Record>) -> bool {
        false
    }

    fn startup_opt_in(&self, _: CustodyRequest<'r, Record>, _: u64) -> bool {
        false
    }

    async fn challenge(
        &self,
        _: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        _: bool,
    ) -> Result<SandboxOwnerChallenge, Self::Error> {
        self.call("challenge");
        Ok(SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: "nonce".into(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        })
    }

    fn holds_prepared_receiver(&self) -> bool {
        false
    }

    fn arm_confirmation(&self, _: Instant) {}

    async fn readback_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'r, Record>,
        _: &ReceiverGrant,
    ) -> Result<Option<Instant>, Self::Error> {
        self.call("readback");
        Ok(Some(self.grant_until))
    }

    async fn readback_acknowledged_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'r, Record>,
        grant: &ReceiverGrant,
        _: &SandboxOwnerAcknowledgement,
    ) -> Result<Option<Instant>, Self::Error> {
        self.readback_grant(scope, request, grant).await
    }

    async fn extend_grant(
        &self,
        _: &WorkScope<'_>,
        request: CustodyRequest<'r, Record>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, Self::Error> {
        let kind = match request {
            CustodyRequest::Operation(_) => "operation",
            CustodyRequest::Active { .. } => "active",
        };
        self.call(format!(
            "extend {kind} {} {}",
            grant.target.epoch, grant.write_fence
        ));
        Ok(Some(self.grant_until))
    }

    async fn acknowledge(
        &self,
        _: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, Self::Error> {
        self.call("acknowledge");
        Ok(SandboxOwnerAcknowledgement {
            owner: confirmation.owner.clone(),
        })
    }

    async fn on_pinned_connection<T, F>(
        &self,
        _: &RuntimeHandle,
        _: &SandboxOwnerAcknowledgement,
        renewal: F,
    ) -> Result<T, Self::Error>
    where
        T: Send,
        F: Future<Output = Result<T, Self::Error>> + Send,
    {
        renewal.await
    }
}

/// The Store reads that the driver takes as functions.
impl Port {
    async fn undispatched_create(
        &self,
        _: &WorkScope<'_>,
        _: &OperationContext,
    ) -> Result<Option<Instant>, &'static str> {
        self.call("create");
        if self.stalled {
            return pending().await;
        }
        Ok(self.undispatched)
    }

    async fn active_receiver_epoch(&self, _: &Record) -> Result<u64, &'static str> {
        self.call("epoch");
        if self.stalled {
            return pending().await;
        }
        Ok(7)
    }

    async fn admitted_operation(
        &self,
        _: &Record,
    ) -> Result<Option<OperationContext>, &'static str> {
        self.call("admitted");
        if self.stalled {
            return pending().await;
        }
        Ok(self.admitted.clone())
    }
}

fn operation_target(ctx: &OperationContext) -> ReceiverTarget {
    ReceiverTarget {
        handle: RuntimeHandle::new("runtime"),
        runtime: RuntimeIdentity {
            sandbox_id: ctx.sandbox_id.0.clone(),
            generation: ctx.runtime_generation,
            boot_id: BOOT.into(),
            home_identity: HOME.into(),
        },
        member: ctx.lease.owner_member.clone(),
        epoch: ctx.owner_epoch,
    }
}

fn operation(kind: MajorOpKind) -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(None, "operation".into(), kind, "manager".into(), 0)
            .unwrap(),
        owner_epoch: 7,
        runtime_generation: 3,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: None,
            controller: None,
        },
    }
}

fn record(status: SandboxStatus, lease: Option<&OperationContext>) -> Record {
    let id = SandboxId("sandbox".into());
    Record {
        status,
        lease: lease.map(|ctx| ctx.lease.clone()),
        binding: RuntimeBinding {
            runtime_id: "runtime".into(),
            runtime_version: "fixture-release".into(),
            provision_generation: Some(3),
            boot_id: Some(BOOT.into()),
            bound_at: "2026-01-01T00:00:00Z".into(),
        },
        attachment: home_attachment(&id),
        id,
    }
}

fn scope(buckets: &[u16], placement_revision: u64) -> WorkScope<'_> {
    WorkScope {
        member_instance_id: "manager",
        protocol: PROTOCOL_VERSION,
        buckets,
        placement_revision,
    }
}

fn shard() -> [u16; 1] {
    [sandbox_shard_id("sandbox")]
}

/// Confirm an operation with the Store reads of this port, as the application does.
async fn operation_authority(
    port: &Port,
    scope: &WorkScope<'_>,
    ctx: &OperationContext,
) -> Result<Option<SandboxOperationAuthority>, &'static str> {
    confirm_operation(port, scope, ctx, Port::undispatched_create).await
}

/// Confirm a Workspace receiver with the Store reads of this port.
async fn workspace_receiver(
    port: &Port,
    scope: &WorkScope<'_>,
    parent: &Record,
) -> Result<Option<RenewableReceiver<Record>>, &'static str> {
    confirm_renewable_workspace(
        port,
        scope,
        parent,
        Borrowed,
        Port::active_receiver_epoch,
        Port::admitted_operation,
        Port::undispatched_create,
    )
    .await
}

/// The grant that a renewal of this receiver extends first.
async fn extended(port: &Port, scope: &WorkScope<'_>, held: &RenewableReceiver<Record>) -> String {
    let renewed = renew(port, scope, held, held.receiver().valid_until).await;
    assert!(renewed.unwrap().is_some());
    port.take().swap_remove(0)
}

const HALF_LEASE: Duration = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS / 2);
const EXCHANGE: [&str; 4] = ["challenge", "readback", "acknowledge", "readback"];

fn then_exchange(first: &[&str]) -> Vec<String> {
    let calls = first.iter().chain(&EXCHANGE);
    calls.map(|call| (*call).to_owned()).collect()
}

#[tokio::test(start_paused = true)]
async fn an_operation_needs_its_shard_and_proves_a_cold_create_before_any_receiver() {
    let ctx = operation(MajorOpKind::ProvisionSandbox);
    let shard = shard();
    let mut port = Port::new();
    let foreign = [shard[0] ^ 1];
    let refused = operation_authority(&port, &scope(&foreign, 3), &ctx).await;
    assert!(refused.unwrap().is_none());
    assert!(port.take().is_empty());

    let until = Instant::now() + Duration::from_secs(1);
    port.undispatched = Some(until);
    let authority = operation_authority(&port, &scope(&shard, 3), &ctx).await;
    assert!(matches!(
        authority,
        Ok(Some(SandboxOperationAuthority::UndispatchedCreate { valid_until })) if valid_until == until
    ));
    assert_eq!(port.take(), ["create"]);

    // A proof that has ended by now no longer replaces the receiver.
    port.undispatched = Some(Instant::now());
    let authority = operation_authority(&port, &scope(&shard, 3), &ctx).await;
    let Ok(Some(SandboxOperationAuthority::Receiver(receiver))) = authority else {
        panic!("the operation has a receiver")
    };
    assert_eq!(receiver.acknowledgement.owner.epoch, 7);
    assert_eq!(port.take(), then_exchange(&["create", "reserve operation"]));

    // A bound controller means that the Create was dispatched.
    let mut dispatched = ctx.clone();
    dispatched.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: "allocation".into(),
        claim: None,
        controller: Some(ProviderObjectVersion {
            uid: "controller".into(),
            resource_version: "1".into(),
        }),
    };
    let authority = operation_authority(&port, &scope(&shard, 3), &dispatched).await;
    assert!(matches!(
        authority,
        Ok(Some(SandboxOperationAuthority::Receiver(_)))
    ));
    assert_eq!(port.take(), then_exchange(&["reserve operation"]));

    port.stalled = true;
    let started = Instant::now();
    let stalled = operation_authority(&port, &scope(&shard, 3), &ctx).await;
    assert_eq!(stalled.err(), Some("deadline"));
    assert_eq!(started.elapsed(), Duration::from_millis(1_500));
}

#[tokio::test(start_paused = true)]
async fn an_active_receiver_is_confirmed_at_the_observed_epoch_for_its_purpose() {
    let shard = shard();
    let port = Port::new();
    let parent = record(SandboxStatus::Active, None);
    let confirmed = confirm_active(
        &port,
        &scope(&shard, 3),
        &parent,
        11,
        ActiveReceiverPurpose::CredentialDelivery,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(confirmed.grant.target.epoch, 12);
    assert_eq!(confirmed.receiver.acknowledgement.owner.epoch, 12);
    assert_eq!(
        port.take(),
        then_exchange(&["reserve CredentialDelivery 11"])
    );
}

#[test]
fn a_request_matches_only_its_own_grant() {
    let shard = shard();
    let scope = scope(&shard, 3);
    let until = Instant::now();
    let changes: [fn(&mut ReceiverGrant); 6] = [
        |grant| grant.target.member = "other".into(),
        |grant| grant.target.epoch = 6,
        |grant| grant.target.handle = RuntimeHandle::new("other"),
        |grant| grant.target.runtime.boot_id = "other".into(),
        |grant| grant.target.runtime.home_identity = "other".into(),
        |grant| grant.write_fence = 0,
    ];

    let parent = record(SandboxStatus::Active, None);
    let active = CustodyRequest::Active {
        sandbox: &parent,
        observed_epoch: 7,
        purpose: ActiveReceiverPurpose::Workspace,
    };
    let mut retained = operation(MajorOpKind::PauseSandbox);
    retained.quiescence_target = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime".into(),
        boot_id: BOOT.into(),
        home_identity: HOME.into(),
    };
    for (request, target, write_fence) in [
        (
            active,
            ReceiverTarget::active(&Borrowed(&parent), "manager", 8).unwrap(),
            5,
        ),
        (
            CustodyRequest::Operation(&retained),
            operation_target(&retained),
            retained.lease.op_fence,
        ),
    ] {
        let grant = ReceiverGrant {
            target,
            write_fence,
            until,
        };
        assert!(request_matches(request, &scope, &grant, Borrowed));
        for change in changes {
            let mut changed = grant.clone();
            change(&mut changed);
            assert!(!request_matches(request, &scope, &changed, Borrowed));
        }
    }

    // An allocation admits only the generation that it was admitted with.
    let create = operation(MajorOpKind::ProvisionSandbox);
    let mut grant = ReceiverGrant {
        target: operation_target(&create),
        write_fence: create.lease.op_fence,
        until,
    };
    let request = CustodyRequest::Operation(&create);
    assert!(request_matches(request, &scope, &grant, Borrowed));
    grant.target.runtime.generation += 1;
    assert!(!request_matches(request, &scope, &grant, Borrowed));
}

#[tokio::test(start_paused = true)]
async fn a_workspace_receiver_follows_the_status_of_its_parent() {
    let shard = shard();
    let here = scope(&shard, 3);
    let create = operation(MajorOpKind::ProvisionSandbox);
    let mut port = Port::new();

    let active = record(SandboxStatus::Active, None);
    let renewable = workspace_receiver(&port, &here, &active)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        port.take(),
        then_exchange(&["epoch", "reserve Workspace 7"])
    );
    assert_eq!(renewable.receiver().acknowledgement.owner.epoch, 8);
    assert_eq!(
        extended(&port, &here, &renewable).await,
        "extend active 8 5"
    );
    // The pin holds its placement: neither another revision nor another bucket renews it.
    let previous = renewable.receiver().valid_until;
    for elsewhere in [scope(&shard, 4), scope(&[shard[0] ^ 1], 3)] {
        let refused = renew(&port, &elsewhere, &renewable, previous).await;
        assert_eq!(refused, Ok(None));
    }
    assert!(port.take().is_empty());

    let provisioning = record(SandboxStatus::Provisioning, Some(&create));
    port.admitted = Some(create.clone());
    let renewable = workspace_receiver(&port, &here, &provisioning)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        port.take(),
        then_exchange(&["admitted", "create", "reserve operation"])
    );
    let pinned = format!("extend operation 7 {}", create.lease.op_fence);
    assert_eq!(extended(&port, &here, &renewable).await, pinned);

    // Without a dispatched Create there is no receiver yet.
    port.undispatched = Some(Instant::now() + Duration::from_secs(1));
    let early = workspace_receiver(&port, &here, &provisioning).await;
    assert!(early.unwrap().is_none());
    assert_eq!(port.take(), ["admitted", "create"]);

    // Another operation on the row never lends its owner.
    port.undispatched = None;
    port.admitted.as_mut().unwrap().lease.op_fence += 1;
    let other = workspace_receiver(&port, &here, &provisioning).await;
    assert!(other.unwrap().is_none());
    assert_eq!(port.take(), ["admitted"]);

    let foreign = [shard[0] ^ 1];
    let pause = operation(MajorOpKind::PauseSandbox);
    for (parent, scope) in [
        (&provisioning, &scope(&foreign, 3)),
        (&record(SandboxStatus::Provisioning, Some(&pause)), &here),
        (&record(SandboxStatus::Provisioning, None), &here),
        (&record(SandboxStatus::Pausing, None), &here),
    ] {
        let refused = workspace_receiver(&port, scope, parent).await;
        assert!(refused.unwrap().is_none());
        assert!(port.take().is_empty());
    }

    port.stalled = true;
    for parent in [&active, &provisioning] {
        let started = Instant::now();
        let stalled = workspace_receiver(&port, &here, parent).await;
        assert_eq!(stalled.err(), Some("deadline"));
        assert_eq!(started.elapsed(), Duration::from_millis(1_500));
    }
}

/// The application boxes these futures behind `Send`, so each one has to be.
#[test]
fn every_custody_future_can_move_between_threads() {
    fn movable<T: Send>(_: T) {}
    #[allow(clippy::too_many_arguments)]
    fn check<'a>(
        port: &'a Port,
        scope: &'a WorkScope<'a>,
        ctx: &'a OperationContext,
        parent: &'a Record,
        renewable: &'a RenewableReceiver<Record>,
        renewals: &'a (dyn BoxedCustody + 'static),
        routing: &'a DispatchRouting,
        now: Instant,
    ) {
        let receiver = renewable.receiver();
        let purpose = ActiveReceiverPurpose::Workspace;
        movable(operation_authority(port, scope, ctx));
        movable(confirm_active(port, scope, parent, 1, purpose));
        movable(workspace_receiver(port, scope, parent));
        movable(renew(port, scope, renewable, now));
        movable(renew_operation(port, scope, ctx, receiver, now));
        let handle = &receiver.handle;
        movable(renewable.send_placed(renewals, routing, handle, async {}));
        // The application sends from a nested future that it boxes as a whole.
        let sent: std::pin::Pin<Box<dyn Future<Output = Option<()>> + Send + 'a>> =
            Box::pin(async move {
                let custody: Arc<dyn BoxedCustody> = Arc::new(Renewals {
                    answer: Ok(None),
                    moves: None,
                    asked: Mutex::default(),
                });
                let effect = async { tokio::task::yield_now().await };
                let sending = async {
                    renewable
                        .send_placed(custody.as_ref(), routing, handle, effect)
                        .await
                };
                tokio::time::timeout_at(now, sending).await.ok().flatten()
            });
        movable(sent);
    }
    let _ = check;
}

async fn active_receiver(port: &Port, scope: &WorkScope<'_>) -> RenewableReceiver<Record> {
    let parent = record(SandboxStatus::Active, None);
    let renewable = workspace_receiver(port, scope, &parent).await;
    port.take();
    renewable.unwrap().unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_renewal_needs_its_placement_and_a_live_lease() {
    let shard = shard();
    let here = scope(&shard, 3);
    let port = Port::new();
    let renewable = active_receiver(&port, &here).await;
    let previous = renewable.receiver().valid_until;

    assert_eq!(
        renew(&port, &scope(&shard, 4), &renewable, previous).await,
        Ok(None)
    );
    assert!(port.take().is_empty());

    tokio::time::advance(HALF_LEASE).await;
    let renewed = renew(&port, &here, &renewable, previous).await;
    assert_eq!(renewed, Ok(Some(previous + HALF_LEASE)));
    assert_eq!(
        port.take(),
        ["extend active 8 5", "challenge", "acknowledge", "readback"]
    );

    // A lease that has ended is not extended.
    tokio::time::advance(HALF_LEASE).await;
    assert_eq!(renew(&port, &here, &renewable, previous).await, Ok(None));
    assert!(port.take().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_operation_renewal_needs_its_shard_and_a_valid_owner() {
    let shard = shard();
    let here = scope(&shard, 3);
    let ctx = operation(MajorOpKind::ProvisionSandbox);
    let port = Port::new();
    let Ok(Some(SandboxOperationAuthority::Receiver(mut receiver))) =
        operation_authority(&port, &here, &ctx).await
    else {
        panic!("the operation has a receiver")
    };
    port.take();
    let previous = receiver.valid_until;

    let foreign = [shard[0] ^ 1];
    let refused = renew_operation(&port, &scope(&foreign, 3), &ctx, &receiver, previous).await;
    assert_eq!(refused, Ok(None));
    let handle = std::mem::replace(&mut receiver.handle, RuntimeHandle::new(""));
    let refused = renew_operation(&port, &here, &ctx, &receiver, previous).await;
    assert_eq!(refused, Ok(None));
    receiver.handle = handle;
    receiver.acknowledgement.owner.epoch = 0;
    let refused = renew_operation(&port, &here, &ctx, &receiver, previous).await;
    assert_eq!(refused, Ok(None));
    receiver.acknowledgement.owner.epoch = 7;
    assert!(port.take().is_empty());

    tokio::time::advance(HALF_LEASE).await;
    let renewed = renew_operation(&port, &here, &ctx, &receiver, previous).await;
    assert_eq!(renewed, Ok(Some(previous + HALF_LEASE)));
    let extended = format!("extend operation 7 {}", ctx.lease.op_fence);
    assert_eq!(
        port.take(),
        [extended.as_str(), "challenge", "acknowledge", "readback"]
    );

    // A lease that has ended is not extended.
    tokio::time::advance(HALF_LEASE).await;
    let ended = renew_operation(&port, &here, &ctx, &receiver, previous).await;
    assert_eq!(ended, Ok(None));
    assert!(port.take().is_empty());
}

/// Publish the manager alone as routing generation `generation`.
fn publish(router: &ShardRouter, generation: u64) {
    let now = Instant::now();
    let manager = Member {
        instance_id: "manager".into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://example.invalid".into(),
        expires_at_ms: 60_000,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 1,
    };
    let update = MembershipUpdate::Confirmed(ConfirmedMembership {
        sequence: generation,
        routing_generation: generation,
        membership: Membership {
            now_ms: 0,
            members: vec![manager],
        },
        sample_started_at: now,
        valid_until: now + Duration::from_secs(60),
    });
    router.replace_membership(&update, now).unwrap();
}

/// Custody as the application keeps it, behind a boxed trait object.
#[async_trait::async_trait]
trait BoxedCustody: Send + Sync {
    async fn renew_boxed(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableReceiver<Record>,
        previous: Instant,
    ) -> Result<Option<Instant>, &'static str>;
}

#[async_trait::async_trait]
impl ReceiverRenewal<Record> for dyn BoxedCustody + '_ {
    type Error = &'static str;

    async fn renew_receiver(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableReceiver<Record>,
        previous: Instant,
    ) -> Result<Option<Instant>, &'static str> {
        self.renew_boxed(scope, receiver, previous).await
    }
}

/// Custody that answers every renewal alike, after an optional move, and
/// records the placement revision and the deadline of each.
struct Renewals {
    answer: Result<Option<Duration>, &'static str>,
    moves: Option<Arc<ShardRouter>>,
    asked: Mutex<Vec<(u64, Instant)>>,
}

#[async_trait::async_trait]
impl BoxedCustody for Renewals {
    async fn renew_boxed(
        &self,
        scope: &WorkScope<'_>,
        _: &RenewableReceiver<Record>,
        previous: Instant,
    ) -> Result<Option<Instant>, &'static str> {
        let asked = (scope.placement_revision, previous);
        self.asked.lock().unwrap().push(asked);
        if let Some(router) = &self.moves {
            publish(router, 2);
        }
        let lease = self.answer?;
        Ok(lease.map(|lease| Instant::now() + lease))
    }
}

#[tokio::test(start_paused = true)]
async fn a_placed_send_ends_when_its_placement_or_its_grant_is_gone() {
    #[derive(Clone, Copy, PartialEq)]
    enum Placement {
        Kept,
        MovedBefore,
        MovedDuring,
        Drained,
    }
    let lease = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS);
    for (answer, placement, finishes, asked) in [
        // Each third of the lease renews it, and the effect outlasts it by 1 ms.
        (Ok(Some(lease)), Placement::Kept, true, 3),
        (Ok(None), Placement::Kept, false, 1),
        (Err("unavailable"), Placement::Kept, false, 1),
        (Ok(Some(lease)), Placement::MovedBefore, false, 0),
        (Ok(Some(lease)), Placement::MovedDuring, false, 1),
        (Ok(Some(lease)), Placement::Drained, false, 0),
    ] {
        let (router, routing) = DispatchRouting::standalone("manager".into());
        publish(&router, 1);
        let view = routing.snapshot(Instant::now()).unwrap();
        let port = Port::new();
        let receiver = active_receiver(&port, &view.work_scope().unwrap()).await;
        match placement {
            Placement::MovedBefore => publish(&router, 2),
            Placement::Drained => router.drain(),
            Placement::Kept | Placement::MovedDuring => {}
        }
        let renewals = Renewals {
            answer,
            moves: (placement == Placement::MovedDuring).then(|| router.clone()),
            asked: Mutex::default(),
        };
        let effect = tokio::time::sleep(lease + Duration::from_millis(1));
        let sent = receiver
            .send_placed(
                &renewals as &dyn BoxedCustody,
                &routing,
                &RuntimeHandle::new("runtime"),
                effect,
            )
            .await;
        assert_eq!(sent.is_some(), finishes);
        let renewed = renewals.asked.lock().unwrap();
        assert_eq!(renewed.len(), asked);
        // Every renewal gets the confirmed placement, the first one the confirmed deadline.
        let placement = view.placement_revision();
        assert!(renewed.iter().all(|(revision, _)| *revision == placement));
        let deadline = receiver.receiver().valid_until;
        assert!(renewed.first().is_none_or(|(_, first)| *first == deadline));
    }
}
