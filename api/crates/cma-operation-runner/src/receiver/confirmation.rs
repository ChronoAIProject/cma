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
    receiver_window_live, ChallengeAdmission, ReceiverChallenge, ReceiverReadbackPlan,
};
use crate::routing::takeover_scope_contains;

/// The exact routed handle, holder and deadline of an observed grant.
pub struct ReceiverConfirmationTarget<'a> {
    pub handle: &'a RuntimeHandle,
    pub member: &'a str,
    pub epoch: u64,
    pub until: Instant,
}

/// The exact acknowledgement and grant that survived the final readback.
pub struct ReceiverConfirmation<G> {
    pub grant: G,
    pub acknowledgement: SandboxOwnerAcknowledgement,
    pub valid_until: Instant,
}

pub trait ReceiverConfirmationPort<R: Send + Sync>: Sync {
    type Grant: Send + Sync;
    type Error: Send;

    fn sandbox_id<'a>(&self, request: &'a R) -> &'a SandboxId;
    fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: R,
    ) -> impl Future<Output = Result<Option<Self::Grant>, Self::Error>> + Send;

    fn grant_target<'a>(&self, grant: &'a Self::Grant) -> ReceiverConfirmationTarget<'a>;
    fn grant_matches(&self, scope: &WorkScope<'_>, request: R, grant: &Self::Grant) -> bool;
    fn grant_owner(&self, grant: &Self::Grant) -> SandboxTransportOwner;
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
        grant: &Self::Grant,
    ) -> impl Future<Output = Result<Option<Instant>, Self::Error>> + Send;
    fn extend_grant(
        &self,
        scope: &WorkScope<'_>,
        request: R,
        grant: &Self::Grant,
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
) -> Result<Option<ReceiverConfirmation<P::Grant>>, P::Error>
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
    let target = port.grant_target(&grant);
    if !port.grant_matches(scope, request, &grant) {
        tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, grant_member = %target.member, owner_epoch = target.epoch, reason = "grant_mismatch", "Sandbox receiver custody confirmation deferred");
        return Ok(None);
    }
    let started = Instant::now();
    if !receiver_window_live(target.until.saturating_duration_since(started).as_nanos()) {
        tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "grant_already_expired", "Sandbox receiver custody confirmation deferred");
        return Ok(None);
    }
    let owner = port.grant_owner(&grant);
    let challenge = tokio::time::timeout_at(
        confirmation_deadline(target.until, deadline),
        port.challenge(target.handle, &owner),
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
        grant_headroom_ns: target
            .until
            .saturating_duration_since(expires_by)
            .as_nanos(),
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
                grant_remaining_ms = target.until.saturating_duration_since(received).as_millis() as u64,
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
            .acknowledge(target.handle, &confirmation)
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
        grant,
        acknowledgement,
        valid_until,
    }))
}

/// Refresh an exact grant under the caller's existing acknowledgement deadline.
// formal: core — Apply challenge admission after the grant extension, then check the exact acknowledgement before reading the grant again. | receiver::receiver_challenge_admission
pub async fn refresh_receiver<P, R>(
    port: &P,
    scope: &WorkScope<'_>,
    request: R,
    grant: &P::Grant,
    owner: SandboxTransportOwner,
    previous: Instant,
) -> Result<Option<Instant>, P::Error>
where
    P: ReceiverConfirmationPort<R>,
    R: Copy + Send + Sync,
{
    if !port.grant_matches(scope, request, grant) {
        return Ok(None);
    }
    // Preproof: the same-epoch grant is still live, and extended.
    let Some(granted_until) = port.extend_grant(scope, request, grant).await? else {
        return Ok(None);
    };
    let target = port.grant_target(grant);
    let started = Instant::now();
    let challenge = port.challenge(target.handle, &owner).await?;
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
    let acknowledgement = port.acknowledge(target.handle, &confirmation).await?;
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
            previous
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
