//! A receiver that does not belong to its pin. Only this module can build one,
//! and its renewal ends before it touches the Store or the Runtime.
use std::time::Duration;

use cma_runtime_wire::{
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxReceiverLease, SandboxTransportOwner,
    },
    wire::v4::RuntimeIdentity,
};
use cma_sandbox_domain::ownership::PROTOCOL_VERSION;

use super::*;

/// No renewal in these tests may reach a call.
struct Untouched;

impl ReceiverConfirmationPort<CustodyRequest<'_, ()>> for Untouched {
    type Error = &'static str;
    const STARTUP_REFRESH_MS: u64 = 0;

    fn sandbox_id<'a>(&self, _: &'a CustodyRequest<'_, ()>) -> &'a SandboxId {
        unreachable!()
    }

    async fn committed_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'_, ()>,
    ) -> Result<Option<ReceiverGrant>, Self::Error> {
        unreachable!()
    }

    fn grant_matches(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'_, ()>,
        _: &ReceiverGrant,
    ) -> bool {
        unreachable!()
    }

    fn custody_timeout(&self) -> Self::Error {
        unreachable!()
    }

    fn offer_conflict(&self) -> Self::Error {
        unreachable!()
    }

    fn startup_eligible(&self, _: CustodyRequest<'_, ()>) -> bool {
        unreachable!()
    }

    fn startup_opt_in(&self, _: CustodyRequest<'_, ()>, _: u64) -> bool {
        unreachable!()
    }

    async fn challenge(
        &self,
        _: &RuntimeHandle,
        _: &SandboxTransportOwner,
        _: bool,
    ) -> Result<SandboxOwnerChallenge, Self::Error> {
        unreachable!()
    }

    fn holds_prepared_receiver(&self) -> bool {
        unreachable!()
    }

    fn arm_confirmation(&self, _: Instant) {
        unreachable!()
    }

    async fn readback_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'_, ()>,
        _: &ReceiverGrant,
    ) -> Result<Option<Instant>, Self::Error> {
        unreachable!()
    }

    async fn readback_acknowledged_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'_, ()>,
        _: &ReceiverGrant,
        _: &SandboxOwnerAcknowledgement,
    ) -> Result<Option<Instant>, Self::Error> {
        unreachable!()
    }

    async fn extend_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'_, ()>,
        _: &ReceiverGrant,
    ) -> Result<Option<Instant>, Self::Error> {
        unreachable!()
    }

    async fn acknowledge(
        &self,
        _: &RuntimeHandle,
        _: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, Self::Error> {
        unreachable!()
    }

    async fn on_pinned_connection<T, F>(
        &self,
        _: &RuntimeHandle,
        _: &SandboxOwnerAcknowledgement,
        _: F,
    ) -> Result<T, Self::Error>
    where
        T: Send,
        F: Future<Output = Result<T, Self::Error>> + Send,
    {
        unreachable!()
    }
}

fn pinned(change: impl FnOnce(&mut RenewableReceiver<()>)) -> RenewableReceiver<()> {
    let sandbox = SandboxId("sandbox".into());
    let target = ReceiverTarget {
        handle: RuntimeHandle::new("runtime"),
        runtime: RuntimeIdentity {
            sandbox_id: sandbox.0.clone(),
            generation: 3,
            boot_id: "boot".into(),
            home_identity: "home".into(),
        },
        member: "manager".into(),
        epoch: 7,
    };
    let mut renewable = RenewableReceiver {
        receiver: ConfirmedSandboxReceiver {
            handle: target.handle.clone(),
            acknowledgement: SandboxOwnerAcknowledgement {
                owner: target.owner(),
            },
            valid_until: Instant::now() + Duration::from_secs(1),
            lease: SandboxReceiverLease::Standard,
        },
        pin: ReceiverPin {
            sandbox,
            parent: (),
            custody: PinnedCustody::Active(ActiveReceiverPurpose::Workspace),
            target,
            write_fence: 5,
            placement_revision: 3,
        },
    };
    change(&mut renewable);
    renewable
}

#[tokio::test(start_paused = true)]
async fn a_receiver_apart_from_its_pin_is_not_renewed() {
    let buckets = [sandbox_shard_id("sandbox")];
    let scope = WorkScope {
        member_instance_id: "manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 3,
    };
    let changes: [fn(&mut RenewableReceiver<()>); 7] = [
        |changed| changed.receiver.handle = RuntimeHandle::new("other"),
        |changed| changed.receiver.acknowledgement.owner.epoch += 1,
        |changed| changed.receiver.acknowledgement.owner.runtime.boot_id = "other".into(),
        |changed| changed.receiver.acknowledgement.owner.runtime.sandbox_id = "other".into(),
        |changed| changed.pin.target.member = "other".into(),
        |changed| changed.pin.target.handle = RuntimeHandle::new("other"),
        |changed| changed.pin.placement_revision += 1,
    ];
    for change in changes {
        let changed = pinned(change);
        let previous = changed.receiver.valid_until;
        assert_eq!(
            renew(&Untouched, &scope, &changed, previous).await,
            Ok(None)
        );
    }

    // A bucket of another Sandbox is another placement.
    assert!(pinned(|_| {}).placed(&scope));
    let foreign = [buckets[0] ^ 1];
    let elsewhere = WorkScope {
        buckets: &foreign,
        ..scope
    };
    let receiver = pinned(|_| {});
    assert!(!receiver.placed(&elsewhere));
    let previous = receiver.receiver.valid_until;
    assert_eq!(
        renew(&Untouched, &elsewhere, &receiver, previous).await,
        Ok(None)
    );
}
