//! The legacy record, Store and Runtime transport behind the Runner's receiver custody.
use crate::sandbox::worker::{
    credential_rotation::CredentialReceiverProof,
    fenced_timeout::{OperationContext, OperationResource},
    SandboxReceiverCustody, WorkspaceReceiverCustody,
};
use cma_operation_runner::receiver::confirmation::{
    ReceiverConfirmation, ReceiverConfirmationPort,
};
use cma_operation_runner::receiver::custody::{
    self, renewal::RenewableReceiver, request_matches, ActiveReceiverPurpose, ReceiverCustodyPort,
};
use cma_operation_runner::receiver::targets::{ReceiverTarget, ReceiverTargetParent};
use cma_sandbox_ops::revive_acquisition::{startup_receiver_opt_in, STARTUP_RECEIVER_REFRESH_MS};
use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{store::SandboxStoreError, Sandbox},
    SandboxId,
};
use layer3_adapter::{
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxTransportOwner,
    },
    RuntimeHandle,
};
use std::{future::Future, sync::Arc};
use tokio::time::Instant;
#[cfg(test)]
use {
    crate::sandbox::worker::fenced_timeout::QuiescenceTarget,
    layer2_core::{agent_ownership::PROTOCOL_VERSION, sandbox::SandboxStatus, sandbox_shard_id},
    layer3_adapter::owner_protocol::{SandboxReceiverLease, SANDBOX_RECEIVER_LEASE_MS},
    std::time::Duration,
};

#[path = "takeover/store_port.rs"]
mod mongo;
#[cfg(test)]
pub(crate) mod receiver_gate_port;
#[path = "takeover/renewal_port.rs"]
mod renewal;
mod startup_rules;
mod target_port;
#[cfg(test)]
mod tests;

pub(crate) use cma_operation_runner::receiver::confirmation::{
    ReceiverGrant, SandboxOperationAuthority,
};
pub(crate) use cma_operation_runner::receiver::renewing_send::ConfirmedSandboxReceiver;
pub(crate) use mongo::MongoOperationGrant;
#[cfg(test)]
pub(crate) use renewal::PinnedForTest;
use startup_rules::startup_receiver_candidate;
use target_port::{reopen_receipt, TakeoverParent};

pub(crate) type CustodyRequest<'a> = custody::CustodyRequest<'a, Sandbox>;
pub(crate) type RenewableSandboxReceiver = RenewableReceiver<Sandbox>;

// formal: core — Project an actual numbered operation into the startup receiver rule. | startup_rules::startup_receiver_candidate
fn startup_eligible(request: CustodyRequest<'_>) -> bool {
    let operation = match request {
        CustodyRequest::Operation(ctx) => Some((
            matches!(ctx.resource, OperationResource::Sandbox),
            ctx.lease.phase,
            ctx.lease.op_kind,
        )),
        CustodyRequest::Active { .. } => None,
    };
    startup_receiver_candidate(operation)
}

/// The two decisions on one request, for the tests that ask them alone.
#[cfg(test)]
trait RequestForTest {
    fn startup_eligible(self) -> bool;
    fn matches(&self, scope: &WorkScope<'_>, grant: &ReceiverGrant) -> bool;
}

#[cfg(test)]
impl RequestForTest for CustodyRequest<'_> {
    fn startup_eligible(self) -> bool {
        startup_eligible(self)
    }

    fn matches(&self, scope: &WorkScope<'_>, grant: &ReceiverGrant) -> bool {
        request_matches::<DurableSandboxReceiverCustody>(*self, scope, grant)
    }
}

#[async_trait::async_trait]
pub(crate) trait ReceiverGrantStore: Send + Sync {
    /// Observe the committed operation lease, or reserve an independent active
    /// grant under the exact incumbent CAS. Resolve an ambiguous commit by
    /// exact readback before returning. Routing alone supplies no authority.
    async fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError>;

    async fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError>;

    /// The Sandbox's committed receiver epoch, zero before one was established.
    async fn active_receiver_epoch(&self, sandbox: &Sandbox) -> Result<u64, SandboxStoreError>;

    /// The Sandbox's admitted, executing major operation, read with majority.
    async fn admitted_operation(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<OperationContext>, SandboxStoreError>;

    /// Use a fresh durable read of the exact grant, lease, parent binding and
    /// member. Return the conservative local deadline of that observation.
    async fn confirm_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError>;

    /// Extend the exact still-live grant at its own epoch, never reserving
    /// another, and return the conservative local deadline of the result.
    async fn renew_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError>;
}

#[async_trait::async_trait]
pub(crate) trait SandboxEpochReceiver: Send + Sync {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError>;

    /// Return the exact acknowledgement of persisted ownership on the
    /// challenged boot. A lost reply needs another fresh challenge.
    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError>;
}

/// The renewal result of a fixture that synthesizes its acknowledgement.
#[cfg(test)]
pub(crate) trait RenewedDeadlineForTest {
    fn renewed_deadline_for_test(
        &self,
        renewed: &Self,
        previous: Instant,
        placed: bool,
    ) -> Option<Instant>;
}

#[cfg(test)]
impl RenewedDeadlineForTest for ConfirmedSandboxReceiver {
    fn renewed_deadline_for_test(
        &self,
        renewed: &Self,
        previous: Instant,
        placed: bool,
    ) -> Option<Instant> {
        let now = Instant::now();
        (placed
            && renewed.handle == self.handle
            && renewed.acknowledgement == self.acknowledgement
            && renewed.lease == self.lease
            && now < previous
            && now < renewed.valid_until)
            .then_some(renewed.valid_until)
    }
}

pub(crate) struct DurableSandboxReceiverCustody {
    store: Arc<dyn ReceiverGrantStore>,
    receiver: Arc<dyn SandboxEpochReceiver>,
}

impl DurableSandboxReceiverCustody {
    pub(crate) fn new(
        store: Arc<dyn ReceiverGrantStore>,
        receiver: Arc<dyn SandboxEpochReceiver>,
    ) -> Self {
        Self { store, receiver }
    }

    // formal: no decision — Confirm the operation through the Runner's custody.
    pub(crate) async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        custody::confirm_operation(self, scope, ctx).await
    }
}

impl ReceiverCustodyPort for DurableSandboxReceiverCustody {
    type Parent = Sandbox;
    type Failure = SandboxStoreError;

    // formal: no decision — Borrow the exact decoded Sandbox for the receiver rules.
    fn target(parent: &Sandbox) -> impl ReceiverTargetParent + '_ {
        TakeoverParent(parent)
    }

    // formal: no decision — Return the existing typed deadline error.
    fn deadline_passed() -> SandboxStoreError {
        custody_timeout()
    }

    // formal: no decision — Forward the exact operation to the Store.
    async fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.store.undispatched_create(scope, ctx).await
    }

    // formal: no decision — Read the committed receiver epoch of the exact Sandbox.
    async fn active_receiver_epoch(&self, parent: &Sandbox) -> Result<u64, SandboxStoreError> {
        self.store.active_receiver_epoch(parent).await
    }

    // formal: no decision — Read the admitted operation of the exact Sandbox.
    async fn admitted_operation(
        &self,
        parent: &Sandbox,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        self.store.admitted_operation(parent).await
    }
}

impl<'request> ReceiverConfirmationPort<CustodyRequest<'request>>
    for DurableSandboxReceiverCustody
{
    type Error = SandboxStoreError;

    const STARTUP_REFRESH_MS: u64 = STARTUP_RECEIVER_REFRESH_MS;

    // formal: no decision — Borrow the Sandbox named by the exact request.
    fn sandbox_id<'a>(&self, request: &'a CustodyRequest<'request>) -> &'a SandboxId {
        match request {
            CustodyRequest::Operation(ctx) => &ctx.sandbox_id,
            CustodyRequest::Active { sandbox, .. } => &sandbox.id,
        }
    }

    // formal: no decision — Forward the original request and scope to the Store.
    async fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'request>,
    ) -> Result<Option<ReceiverGrant>, Self::Error> {
        self.store.committed_grant(scope, request).await
    }

    // formal: core — Compare the grant with the exact legacy request in the Runner. | receiver::receiver_grant_matches
    fn grant_matches(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'request>,
        grant: &ReceiverGrant,
    ) -> bool {
        request_matches::<Self>(request, scope, grant)
    }

    // formal: no decision — Return the existing typed deadline error.
    fn custody_timeout(&self) -> SandboxStoreError {
        custody_timeout()
    }

    // formal: no decision — Return the existing conflict error.
    fn offer_conflict(&self) -> SandboxStoreError {
        SandboxStoreError::Conflict
    }

    // formal: core — Read the eligibility of the exact numbered operation. | startup_rules::startup_receiver_candidate
    fn startup_eligible(&self, request: CustodyRequest<'request>) -> bool {
        startup_eligible(request)
    }

    // formal: core — Pass the eligibility and the sampled grant time to the landed opt-in. | revive_acquisition::startup_receiver_opt_in
    fn startup_opt_in(&self, request: CustodyRequest<'request>, grant_remaining_ms: u64) -> bool {
        startup_receiver_opt_in(startup_eligible(request), grant_remaining_ms)
    }

    // formal: no decision — Forward the handle, owner and startup request to the existing Runtime challenge.
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        self.receiver
            .challenge(handle, owner, startup_receiver)
            .await
    }

    // formal: no decision — Read whether this task holds the prepared Revive receiver.
    fn holds_prepared_receiver(&self) -> bool {
        layer3_adapter::hosted::has_prepared_revive_receiver()
    }

    // formal: no decision — Forward the bound to the prepared Revive confirmation.
    fn arm_confirmation(&self, until: Instant) {
        layer3_adapter::hosted::arm_prepared_revive_confirm(until);
    }

    // formal: no decision — Let the prepared Revive transport qualify its receiver after the existing Store readback.
    async fn readback_acknowledged_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'request>,
        grant: &ReceiverGrant,
        acknowledgement: &SandboxOwnerAcknowledgement,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        layer3_adapter::hosted::qualify_prepared_revive_receiver(
            acknowledgement,
            self.store.confirm_grant(scope, request, grant),
            |error| SandboxStoreError::Unavailable(error.to_string()),
        )
        .await
    }

    // formal: no decision — Run the renewal in the pinned connection scope of the acknowledged owner.
    async fn on_pinned_connection<T, F>(
        &self,
        handle: &RuntimeHandle,
        acknowledgement: &SandboxOwnerAcknowledgement,
        renewal: F,
    ) -> Result<T, SandboxStoreError>
    where
        T: Send,
        F: Future<Output = Result<T, SandboxStoreError>> + Send,
    {
        layer3_adapter::hosted::with_pinned_sandbox_owner_renewal(
            handle,
            acknowledgement,
            renewal,
            |error| SandboxStoreError::Unavailable(error.to_string()),
        )
        .await
    }

    // formal: no decision — Forward the exact request, scope and grant to the existing Store readback.
    async fn readback_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'request>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.store.confirm_grant(scope, request, grant).await
    }

    // formal: no decision — Forward the original renewal request, scope and grant to the Store.
    async fn extend_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'request>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.store.renew_grant(scope, request, grant).await
    }

    // formal: no decision — Forward the exact confirmation and handle to the Runtime.
    async fn acknowledge(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        self.receiver.confirm(handle, confirmation).await
    }
}

fn custody_timeout() -> SandboxStoreError {
    SandboxStoreError::Unavailable("Sandbox receiver custody deadline passed".into())
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for DurableSandboxReceiverCustody {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        committed: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        DurableSandboxReceiverCustody::confirm_operation(self, scope, committed).await
    }

    // formal: no decision — Forward the exact operation renewal to shared custody.
    async fn renew_operation_receiver(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
        receiver: &ConfirmedSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.renew_operation(scope, claim, receiver, previous).await
    }

    async fn confirm_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        observed_epoch: u64,
    ) -> Result<Option<CredentialReceiverProof>, SandboxStoreError> {
        let purpose = ActiveReceiverPurpose::CredentialDelivery;
        let confirmed =
            custody::confirm_active(self, scope, sandbox, observed_epoch, purpose).await?;
        Ok(confirmed.map(
            |ReceiverConfirmation { receiver, .. }| CredentialReceiverProof {
                runtime: receiver.acknowledgement.owner.runtime.clone(),
                owner_epoch: receiver.acknowledgement.owner.epoch,
                // The rotation must present this exact acknowledged owner.
                receiver,
            },
        ))
    }
}

#[async_trait::async_trait]
impl WorkspaceReceiverCustody for DurableSandboxReceiverCustody {
    async fn confirm_renewable_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError> {
        self.confirm_renewable_workspace(scope, sandbox).await
    }

    async fn renew_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.renew(scope, receiver, previous).await
    }
}
