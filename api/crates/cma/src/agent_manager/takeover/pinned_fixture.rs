//! Workspace receivers for test custody without durable grants.
//!
//! The Runner builds a renewable receiver only from a grant that it confirmed.
//! A fixture therefore goes through that same confirmation, on a port that
//! grants and acknowledges exactly the owner the test names.
use super::*;

struct Acknowledged {
    handle: RuntimeHandle,
    acknowledgement: SandboxOwnerAcknowledgement,
    until: Instant,
}

/// The receiver `handle`, confirmed for a Workspace mutation of `parent` under
/// `scope` for one standard lease from now. Its renewal is the custody's own.
pub(crate) async fn confirmed_for_tests(
    handle: RuntimeHandle,
    acknowledgement: SandboxOwnerAcknowledgement,
    parent: &Sandbox,
    scope: &WorkScope<'_>,
) -> RenewableSandboxReceiver {
    // The fixture stands for an independent receiver, whatever the parent's status.
    let mut parent = parent.clone();
    parent.status = SandboxStatus::Active;
    let port = Acknowledged {
        handle,
        acknowledgement,
        until: Instant::now() + Duration::from_secs(60),
    };
    custody::renewal::confirm_renewable_workspace(
        &port,
        scope,
        &parent,
        TakeoverParent,
        Acknowledged::epoch,
        Acknowledged::no_operation,
        Acknowledged::no_create,
    )
    .await
    .expect("the fixture confirms its receiver")
    .expect("the fixture owns the parent's bucket")
}

impl Acknowledged {
    async fn epoch(&self, _: &Sandbox) -> Result<u64, SandboxStoreError> {
        Ok(self.acknowledgement.owner.epoch)
    }

    async fn no_operation(
        &self,
        _: &Sandbox,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        Ok(None)
    }

    async fn no_create(
        &self,
        _: &WorkScope<'_>,
        _: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        Ok(None)
    }
}

impl<'request> ReceiverConfirmationPort<CustodyRequest<'request>> for Acknowledged {
    type Error = SandboxStoreError;

    const STARTUP_REFRESH_MS: u64 = STARTUP_RECEIVER_REFRESH_MS;

    fn sandbox_id<'a>(&self, request: &'a CustodyRequest<'request>) -> &'a SandboxId {
        match request {
            CustodyRequest::Operation(ctx) => &ctx.sandbox_id,
            CustodyRequest::Active { sandbox, .. } => &sandbox.id,
        }
    }

    async fn committed_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'request>,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let owner = &self.acknowledgement.owner;
        Ok(Some(ReceiverGrant {
            target: ReceiverTarget {
                handle: self.handle.clone(),
                runtime: owner.runtime.clone(),
                member: owner.instance_id.clone(),
                epoch: owner.epoch,
            },
            write_fence: 1,
            until: self.until,
        }))
    }

    /// The test names the owner; the parent need not carry its runtime.
    fn grant_matches(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'request>,
        _: &ReceiverGrant,
    ) -> bool {
        true
    }

    fn custody_timeout(&self) -> SandboxStoreError {
        custody_timeout()
    }

    fn offer_conflict(&self) -> SandboxStoreError {
        SandboxStoreError::Conflict
    }

    fn startup_eligible(&self, _: CustodyRequest<'request>) -> bool {
        false
    }

    fn startup_opt_in(&self, _: CustodyRequest<'request>, _: u64) -> bool {
        false
    }

    async fn challenge(
        &self,
        _: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        _: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        Ok(SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: "fixture-nonce".into(),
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
        _: CustodyRequest<'request>,
        _: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        Ok(Some(self.until))
    }

    async fn readback_acknowledged_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'request>,
        _: &ReceiverGrant,
        _: &SandboxOwnerAcknowledgement,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        Ok(Some(self.until))
    }

    /// Test custody renews by itself, never through this port.
    async fn extend_grant(
        &self,
        _: &WorkScope<'_>,
        _: CustodyRequest<'request>,
        _: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        Ok(None)
    }

    async fn acknowledge(
        &self,
        _: &RuntimeHandle,
        _: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        Ok(self.acknowledgement.clone())
    }

    async fn on_pinned_connection<T, F>(
        &self,
        _: &RuntimeHandle,
        _: &SandboxOwnerAcknowledgement,
        renewal: F,
    ) -> Result<T, SandboxStoreError>
    where
        T: Send,
        F: Future<Output = Result<T, SandboxStoreError>> + Send,
    {
        renewal.await
    }
}
