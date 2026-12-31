//! Owner confirmation on an exact reserved Sandbox receiver.

use cma_runtime_wire::{
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxOwnerToken, SandboxTransportOwner, SANDBOX_RECEIVER_LEASE_MS,
    },
    runtime::RuntimeHandle,
};
use cma_sandbox_domain::placement::WorkScope;
use cma_types::{sandbox_shard_id, SandboxId};
use std::{future::Future, time::Duration};
use tokio::time::Instant;

use super::{
    receiver_challenge_admission, receiver_owner_echo_matches, receiver_readback_plan,
    receiver_window_live, ChallengeAdmission, ReceiverChallenge, ReceiverGrantObservation,
    ReceiverIdentityEvidence, ReceiverReadbackPlan,
};
use crate::routing::takeover_scope_contains;

use super::{renewing_send::ConfirmedSandboxReceiver, targets::ReceiverTarget};

/// The exact target that the existing Store reserved or read back.
#[derive(Clone)]
pub struct ReceiverGrant {
    pub target: ReceiverTarget,
    pub write_fence: u64,
    pub until: Instant,
}

impl ReceiverGrant {
    // formal: no decision — Borrow the exact grant coordinates and the independently returned runtime handle.
    pub fn identity(&self) -> ReceiverIdentityEvidence<'_> {
        ReceiverIdentityEvidence::Grant {
            target: self.target.identity(),
            write_fence: self.write_fence,
        }
    }

    // formal: no decision — Borrow the recorded runtime, member, epoch and fence fields.
    pub fn observation(&self) -> ReceiverGrantObservation<'_> {
        ReceiverGrantObservation {
            sandbox: &self.target.runtime.sandbox_id,
            member: &self.target.member,
            epoch: self.target.epoch,
            fence: self.write_fence,
            generation: self.target.runtime.generation,
            boot: &self.target.runtime.boot_id,
            home: &self.target.runtime.home_identity,
        }
    }
}

/// The committed operation can proceed with a receiver or a durable proof
/// that its cold Create allocation has yet to be dispatched.
pub enum SandboxOperationAuthority {
    Receiver(ConfirmedSandboxReceiver),
    UndispatchedCreate { valid_until: Instant },
}

/// The exact acknowledgement and grant that survived the final readback.
pub struct ReceiverConfirmation {
    pub grant: ReceiverGrant,
    pub receiver: ConfirmedSandboxReceiver,
}

pub trait ReceiverConfirmationPort<R: Send + Sync>: Sync {
    type Error: Send;

    fn sandbox_id<'a>(&self, request: &'a R) -> &'a SandboxId;
    fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: R,
    ) -> impl Future<Output = Result<Option<ReceiverGrant>, Self::Error>> + Send;

    fn grant_matches(&self, scope: &WorkScope<'_>, request: R, grant: &ReceiverGrant) -> bool;
    fn custody_timeout(&self) -> Self::Error;

    fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> impl Future<Output = Result<SandboxOwnerChallenge, Self::Error>> + Send;
    fn readback_grant(
        &self,
        scope: &WorkScope<'_>,
        request: R,
        grant: &ReceiverGrant,
    ) -> impl Future<Output = Result<Option<Instant>, Self::Error>> + Send;
    fn extend_grant(
        &self,
        scope: &WorkScope<'_>,
        request: R,
        grant: &ReceiverGrant,
    ) -> impl Future<Output = Result<Option<Instant>, Self::Error>> + Send;

    fn acknowledge(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> impl Future<Output = Result<SandboxOwnerAcknowledgement, Self::Error>> + Send;
}

// formal: core — Use the checked challenge evidence and validate the exact acknowledgement between the two Store readbacks. | receiver::receiver_challenge_admission
pub async fn confirm_receiver<P, R>(
    port: &P,
    scope: &WorkScope<'_>,
    request: R,
    deadline: Instant,
) -> Result<Option<ReceiverConfirmation>, P::Error>
where
    P: ReceiverConfirmationPort<R>,
    R: Copy + Send + Sync,
{
    let sandbox_id = port.sandbox_id(&request);
    if !takeover_scope_contains(scope, sandbox_shard_id(sandbox_id.as_str())) {
        tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, reason = "sandbox_outside_scope", "Sandbox receiver custody confirmation skipped");
        return Ok(None);
    }
    let Some(grant) = tokio::time::timeout_at(deadline, port.committed_grant(scope, request))
        .await
        .map_err(|_| port.custody_timeout())??
    else {
        tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, reason = "grant_not_reserved", "Sandbox receiver custody confirmation deferred");
        return Ok(None);
    };
    let target = &grant.target;
    if !port.grant_matches(scope, request, &grant) {
        tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, grant_member = %target.member, owner_epoch = target.epoch, reason = "grant_mismatch", "Sandbox receiver custody confirmation deferred");
        return Ok(None);
    }
    let started = Instant::now();
    if !receiver_window_live(grant.until.saturating_duration_since(started).as_nanos()) {
        tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "grant_already_expired", "Sandbox receiver custody confirmation deferred");
        return Ok(None);
    }
    let owner = target.owner();
    let challenge = tokio::time::timeout_at(
        confirmation_deadline(grant.until, deadline),
        port.challenge(&target.handle, &owner),
    )
    .await
    .map_err(|_| port.custody_timeout())??;
    let received = Instant::now();
    let lifetime = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS);
    let valid_until = started + lifetime;
    let expires_by = received + lifetime;
    match receiver_challenge_admission(ReceiverChallenge {
        requested_owner: owner_token(&owner),
        echoed_owner: owner_token(&challenge.owner),
        nonce: &challenge.nonce,
        advertised_lease_ms: challenge.valid_for_ms,
        required_lease_ms: SANDBOX_RECEIVER_LEASE_MS,
        local_remaining_ns: Some(valid_until.saturating_duration_since(received).as_nanos()),
        grant_headroom_ns: grant.until.saturating_duration_since(expires_by).as_nanos(),
    }) {
        ChallengeAdmission::InvalidChallenge => {
            tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "challenge_invalid", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        ChallengeAdmission::GrantTooShort => {
            tracing::warn!(
                target: "cma::agent_manager::takeover",
                %sandbox_id,
                member = scope.member_instance_id,
                owner_epoch = target.epoch,
                grant_remaining_ms = grant.until.saturating_duration_since(received).as_millis() as u64,
                challenge_ms = received.saturating_duration_since(started).as_millis() as u64,
                receiver_lease_ms = SANDBOX_RECEIVER_LEASE_MS,
                reason = "grant_shorter_than_receiver_lease",
                "Sandbox receiver custody confirmation deferred"
            );
            return Ok(None);
        }
        ChallengeAdmission::Admit => {}
    }
    let confirmation = SandboxOwnerConfirmation {
        owner,
        nonce: challenge.nonce,
    };
    let acknowledgement = tokio::time::timeout_at(confirmation_deadline(valid_until, deadline), async {
        match readback_plan(port.readback_grant(scope, request, &grant).await?, expires_by, || None) {
            ReceiverReadbackPlan::Missing => {
                tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "pre_confirm_grant_missing", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            ReceiverReadbackPlan::Refuse(proved_until) => {
                tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, proved_remaining_ms = proved_until.saturating_duration_since(received).as_millis() as u64, receiver_lease_ms = SANDBOX_RECEIVER_LEASE_MS, reason = "pre_confirm_grant_shorter_than_lease", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            ReceiverReadbackPlan::Grant(_) => {}
        }
        let acknowledgement = port
            .acknowledge(&target.handle, &confirmation)
            .await?;
        if !receiver_owner_echo_matches(owner_token(&confirmation.owner), owner_token(&acknowledgement.owner)) {
            tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "acknowledgement_owner_mismatch", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        match readback_plan(
            port.readback_grant(scope, request, &grant).await?,
            expires_by,
            || Some(valid_until.saturating_duration_since(Instant::now()).as_nanos()),
        ) {
            ReceiverReadbackPlan::Missing => {
                tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "post_ack_grant_missing", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            ReceiverReadbackPlan::Refuse(_) => {
                tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "post_ack_deadline_exceeded", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            ReceiverReadbackPlan::Grant(_) => {}
        }
        Ok(Some(acknowledgement))
    })
    .await
    .map_err(|_| port.custody_timeout())??;
    Ok(acknowledgement.map(|acknowledgement| ReceiverConfirmation {
        receiver: ConfirmedSandboxReceiver {
            handle: grant.target.handle.clone(),
            acknowledgement,
            valid_until,
        },
        grant,
    }))
}

/// Refresh an exact grant under the caller's existing acknowledgement deadline.
/// The pinned `grant.until` is that previous deadline. The Store supplies a
/// fresh grant deadline for both the extension and the final readback.
// formal: core — Apply challenge admission after the grant extension, then check the exact acknowledgement before reading the grant again. | receiver::receiver_challenge_admission
pub async fn refresh_receiver<P, R>(
    port: &P,
    scope: &WorkScope<'_>,
    request: R,
    grant: &ReceiverGrant,
) -> Result<Option<Instant>, P::Error>
where
    P: ReceiverConfirmationPort<R>,
    R: Copy + Send + Sync,
{
    let target = &grant.target;
    let owner = target.owner();
    if !port.grant_matches(scope, request, grant) {
        return Ok(None);
    }
    // Preproof: the same-epoch grant is still live, and extended.
    let Some(granted_until) = port.extend_grant(scope, request, grant).await? else {
        return Ok(None);
    };
    let started = Instant::now();
    let challenge = port.challenge(&target.handle, &owner).await?;
    let received = Instant::now();
    let lifetime = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS);
    let valid_until = started + lifetime;
    let expires_by = received + lifetime;
    if receiver_challenge_admission(ReceiverChallenge {
        requested_owner: owner_token(&owner),
        echoed_owner: owner_token(&challenge.owner),
        nonce: &challenge.nonce,
        advertised_lease_ms: challenge.valid_for_ms,
        required_lease_ms: SANDBOX_RECEIVER_LEASE_MS,
        // Renewal is bounded by the previous acknowledgement and checks it again after readback.
        local_remaining_ns: None,
        grant_headroom_ns: granted_until
            .saturating_duration_since(expires_by)
            .as_nanos(),
    }) != ChallengeAdmission::Admit
    {
        return Ok(None);
    }
    let confirmation = SandboxOwnerConfirmation {
        owner,
        nonce: challenge.nonce,
    };
    let acknowledgement = port.acknowledge(&target.handle, &confirmation).await?;
    if !receiver_owner_echo_matches(
        owner_token(&confirmation.owner),
        owner_token(&acknowledgement.owner),
    ) {
        return Ok(None);
    }
    // Postproof: the grant survived the acknowledgement.
    let readback = port.readback_grant(scope, request, grant).await?;
    let plan = readback_plan(readback, expires_by, || {
        Some(
            grant
                .until
                .saturating_duration_since(Instant::now())
                .as_nanos(),
        )
    });
    Ok(matches!(plan, ReceiverReadbackPlan::Grant(_)).then_some(valid_until))
}

// formal: core — Project the difference between the observed deadlines to select the earlier Instant. | receiver::receiver_window_live
fn confirmation_deadline(receiver: Instant, request: Instant) -> Instant {
    if receiver_window_live(request.saturating_duration_since(receiver).as_nanos()) {
        receiver
    } else {
        request
    }
}

// formal: no decision — Borrow the wire protocol, holder and runtime coordinates without changing them.
pub fn owner_token(owner: &SandboxTransportOwner) -> SandboxOwnerToken<'_> {
    SandboxOwnerToken {
        protocol: owner.protocol,
        member: &owner.instance_id,
        epoch: owner.epoch,
        sandbox: &owner.runtime.sandbox_id,
        generation: owner.runtime.generation,
        boot: &owner.runtime.boot_id,
        home: &owner.runtime.home_identity,
    }
}

// formal: core — Project the observed clock spans into the receiver readback rule. | receiver::receiver_readback_plan
fn readback_plan(
    deadline: Option<Instant>,
    expires_by: Instant,
    local_remaining: impl FnOnce() -> Option<u128>,
) -> ReceiverReadbackPlan<Instant> {
    match deadline {
        Some(until) => {
            let local_remaining = local_remaining();
            let grant_remaining = until.saturating_duration_since(expires_by).as_nanos();
            receiver_readback_plan(Some((until, grant_remaining)), local_remaining)
        }
        None => receiver_readback_plan(None, None),
    }
}
