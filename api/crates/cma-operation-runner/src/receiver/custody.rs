//! Custody of one Sandbox receiver: confirm it for an operation, an Active
//! parent or a Workspace mutation, and keep it at its confirmed epoch.
//!
//! The legacy record, its Store reads and the Runtime transport stay behind
//! [`ReceiverCustodyPort`].

use std::{future::Future, time::Duration};

use cma_sandbox_domain::placement::WorkScope;
use cma_types::{sandbox_shard_id, SandboxId};
use tokio::time::Instant;

use super::{
    confirmation::{
        confirm_receiver, ReceiverConfirmation, ReceiverConfirmationPort, ReceiverGrant,
        SandboxOperationAuthority,
    },
    image_update_grant_generation_matches, operation_grant_route, receiver_grant_matches,
    receiver_identity_evidence_matches, receiver_window_live,
    targets::{ReceiverTarget, ReceiverTargetParent},
    undispatched_create_scope, OperationGrantRoute, ReceiverGrantCustody, ReceiverIdentityEvidence,
};
use crate::{fenced_timeout::OperationContext, routing::takeover_scope_contains};

pub mod renewal;

const CONFIRMATION_BUDGET: Duration = Duration::from_millis(1_500);

/// The Sandbox-owned effect an Active receiver grant authorizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveReceiverPurpose {
    /// Credential delivery; reservable only while a delivery is due.
    CredentialDelivery,
    /// A Workspace mutation on the Active runtime.
    Workspace,
}

/// The exact durable custody that one receiver is confirmed under.
pub enum CustodyRequest<'a, Parent> {
    Operation(&'a OperationContext),
    Active {
        sandbox: &'a Parent,
        observed_epoch: u64,
        purpose: ActiveReceiverPurpose,
    },
}

// A derive would ask for a copyable parent, although only its borrow is copied.
impl<Parent> Clone for CustodyRequest<'_, Parent> {
    // formal: no decision — Copy the borrowed request.
    fn clone(&self) -> Self {
        *self
    }
}

impl<Parent> Copy for CustodyRequest<'_, Parent> {}

/// The legacy record and the Store reads of receiver custody, beside the
/// exchange itself.
pub trait ReceiverCustodyPort:
    Sized
    + for<'r> ReceiverConfirmationPort<
        CustodyRequest<'r, <Self as ReceiverCustodyPort>::Parent>,
        Error = <Self as ReceiverCustodyPort>::Failure,
    >
{
    /// The persisted Sandbox record.
    type Parent: Clone + Send + Sync;
    type Failure: Send;

    /// Borrow the exact record for the receiver rules.
    fn target(parent: &Self::Parent) -> impl ReceiverTargetParent + '_;
    /// The error of an exchange that did not finish within its budget.
    fn deadline_passed() -> Self::Failure;

    /// Prove from the Store that the operation has not dispatched its Create.
    fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> impl Future<Output = Result<Option<Instant>, Self::Failure>> + Send;
    /// The Sandbox's committed receiver epoch, zero before one was established.
    fn active_receiver_epoch(
        &self,
        parent: &Self::Parent,
    ) -> impl Future<Output = Result<u64, Self::Failure>> + Send;
    /// The Sandbox's admitted, executing major operation, read with majority.
    fn admitted_operation(
        &self,
        parent: &Self::Parent,
    ) -> impl Future<Output = Result<Option<OperationContext>, Self::Failure>> + Send;
}

/// Confirm the receiver of a committed operation, or prove that its cold
/// Create has yet to be dispatched.
// formal: core — Require the operation's shard before one deadline covers the Create proof and the confirmation. | routing::takeover_scope_contains
pub async fn confirm_operation<Port: ReceiverCustodyPort>(
    port: &Port,
    scope: &WorkScope<'_>,
    ctx: &OperationContext,
) -> Result<Option<SandboxOperationAuthority>, Port::Failure> {
    if !scope_contains(scope, &ctx.sandbox_id) {
        return Ok(None);
    }
    let deadline = Instant::now() + CONFIRMATION_BUDGET;
    if let Some(valid_until) = undispatched_create(port, scope, ctx, deadline).await? {
        return Ok(Some(SandboxOperationAuthority::UndispatchedCreate {
            valid_until,
        }));
    }
    let confirmed = confirm_receiver(port, scope, CustodyRequest::Operation(ctx), deadline).await?;
    Ok(confirmed.map(|confirmed| SandboxOperationAuthority::Receiver(confirmed.receiver)))
}

/// Confirm the independent receiver of an Active parent for one effect.
// formal: core — Run the checked confirmation on the observed epoch and the exact purpose. | receiver::receiver_challenge_admission
pub async fn confirm_active<Port: ReceiverCustodyPort>(
    port: &Port,
    scope: &WorkScope<'_>,
    sandbox: &Port::Parent,
    observed_epoch: u64,
    purpose: ActiveReceiverPurpose,
) -> Result<Option<ReceiverConfirmation>, Port::Failure> {
    let request = CustodyRequest::Active {
        sandbox,
        observed_epoch,
        purpose,
    };
    confirm_receiver(port, scope, request, Instant::now() + CONFIRMATION_BUDGET).await
}

/// A durable proof, valid until the returned instant, that the cold Create
/// allocation of `ctx` has yet to be dispatched.
// formal: core — Offer only an unbound allocation to the Store, then sample the returned deadline. | receiver::undispatched_create_scope
async fn undispatched_create<Port: ReceiverCustodyPort>(
    port: &Port,
    scope: &WorkScope<'_>,
    ctx: &OperationContext,
    deadline: Instant,
) -> Result<Option<Instant>, Port::Failure> {
    if !undispatched_create_scope(None, &ctx.quiescence_target) {
        return Ok(None);
    }
    let read = port.undispatched_create(scope, ctx);
    let undispatched = tokio::time::timeout_at(deadline, read)
        .await
        .map_err(|_| Port::deadline_passed())??;
    let Some(until) = undispatched else {
        return Ok(None);
    };
    let remaining = until.saturating_duration_since(Instant::now());
    Ok(receiver_window_live(remaining.as_nanos()).then_some(until))
}

/// Whether `grant` is the one that `request` names, on its exact target.
// formal: core — Apply the verified route after grant custody and compare the exact returned and reconstructed target. | receiver::receiver_identity_evidence_matches
pub fn request_matches<Port: ReceiverCustodyPort>(
    request: CustodyRequest<'_, Port::Parent>,
    scope: &WorkScope<'_>,
    grant: &ReceiverGrant,
) -> bool {
    match request {
        CustodyRequest::Operation(ctx) => {
            let custody = ReceiverGrantCustody::Operation {
                member: &ctx.lease.owner_member,
                epoch: ctx.owner_epoch,
                fence: ctx.lease.op_fence,
            };
            receiver_grant_matches(
                ctx.sandbox_id.as_str(),
                scope.member_instance_id,
                custody,
                grant.observation(),
            ) && operation_grant_matches(ctx, grant)
        }
        CustodyRequest::Active {
            sandbox,
            observed_epoch,
            ..
        } => {
            let parent = Port::target(sandbox);
            if !receiver_grant_matches(
                parent.record().id.as_str(),
                scope.member_instance_id,
                ReceiverGrantCustody::Active { observed_epoch },
                grant.observation(),
            ) {
                return false;
            }
            let target = ReceiverTarget::active(&parent, &grant.target.member, grant.target.epoch);
            same_target(target.as_ref(), grant)
        }
    }
}

// formal: core — Route the grant by the operation and compare the generation or target that this route requires. | receiver::operation_grant_route
fn operation_grant_matches(ctx: &OperationContext, grant: &ReceiverGrant) -> bool {
    let granted = &grant.target;
    match operation_grant_route(
        ctx.lease.op_kind,
        &ctx.quiescence_target,
        ctx.runtime_generation,
        granted.runtime.generation,
    ) {
        OperationGrantRoute::CheckReviveReplacement => ReceiverTarget::matches_revive_replacement(
            ctx,
            granted.handle.as_str(),
            &granted.runtime.boot_id,
            &granted.runtime.home_identity,
        ),
        OperationGrantRoute::CheckRetainedReceiver => {
            same_target(ReceiverTarget::retained_operation(ctx).as_ref(), grant)
        }
        OperationGrantRoute::CheckImageGeneration => image_update_grant_generation_matches(
            ctx.lease.phase,
            ctx.runtime_generation,
            granted.runtime.generation,
        ),
        OperationGrantRoute::Admit => true,
        OperationGrantRoute::Refuse => false,
    }
}

// formal: core — Refuse a missing target, then compare the exact identity of both. | receiver::receiver_identity_evidence_matches
fn same_target(target: Option<&ReceiverTarget>, grant: &ReceiverGrant) -> bool {
    let Some(target) = target else {
        return false;
    };
    receiver_identity_evidence_matches(
        ReceiverIdentityEvidence::Target(target.identity()),
        ReceiverIdentityEvidence::Target(grant.target.identity()),
    )
}

// formal: core — Resolve the canonical Sandbox shard, then apply the receiver routing contract. | routing::takeover_scope_contains
fn scope_contains(scope: &WorkScope<'_>, id: &SandboxId) -> bool {
    takeover_scope_contains(scope, sandbox_shard_id(id.as_str()))
}
