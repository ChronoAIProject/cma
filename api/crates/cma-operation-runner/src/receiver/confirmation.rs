//! Owner confirmation on an exact reserved Sandbox receiver.

use cma_runtime_wire::{
    owner_protocol::{
        sandbox_receiver_offer, SandboxOwnerAcknowledgement, SandboxOwnerChallenge,
        SandboxOwnerConfirmation, SandboxOwnerToken, SandboxReceiverLease, SandboxTransportOwner,
        SANDBOX_RECEIVER_LEASE_MS,
    },
    runtime::RuntimeHandle,
};
use cma_sandbox_domain::placement::WorkScope;
use cma_types::{sandbox_shard_id, SandboxId};
use std::{future::Future, time::Duration};
use tokio::time::Instant;

use super::{
    receiver_challenge_admission, receiver_owner_echo_matches, receiver_readback_plan,
    receiver_refresh_may_start, receiver_window_live, ChallengeAdmission, ReceiverChallenge, ReceiverGrantObservation,
    ReceiverIdentityEvidence, ReceiverReadbackPlan,
};
use crate::receiver_renewal::{
    accepts_pinned_receiver_offer, pinned_renewal_challenge, renewal_deadline,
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

/// The Store, Runtime and transport effects around one receiver exchange.
///
/// No method has a default. A caller without a prepared or pinned transport
/// says so itself.
pub trait ReceiverConfirmationPort<R: Send + Sync>: Sync {
    type Error: Send;

    /// The grant time that a pinned startup receiver needs before it is renewed.
    const STARTUP_REFRESH_MS: u64;

    fn sandbox_id<'a>(&self, request: &'a R) -> &'a SandboxId;
    fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: R,
    ) -> impl Future<Output = Result<Option<ReceiverGrant>, Self::Error>> + Send;

    fn grant_matches(&self, scope: &WorkScope<'_>, request: R, grant: &ReceiverGrant) -> bool;
    fn custody_timeout(&self) -> Self::Error;
    /// The error of a renewal whose receiver offers another lease than the installed one.
    fn offer_conflict(&self) -> Self::Error;

    /// Whether this request can hold a startup receiver.
    fn startup_eligible(&self, request: R) -> bool;
    /// Whether the first challenge asks for the startup offer when the grant has this long left.
    fn startup_opt_in(&self, request: R, grant_remaining_ms: u64) -> bool;
    fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> impl Future<Output = Result<SandboxOwnerChallenge, Self::Error>> + Send;

    /// Whether this attempt holds a prepared transport, which must not start
    /// an exchange that the grant cannot cover.
    fn holds_prepared_receiver(&self) -> bool;
    /// Bound the prepared acknowledgement by the grant, the request and the local lease.
    fn arm_confirmation(&self, until: Instant);

    fn readback_grant(
        &self,
        scope: &WorkScope<'_>,
        request: R,
        grant: &ReceiverGrant,
    ) -> impl Future<Output = Result<Option<Instant>, Self::Error>> + Send;
    /// Read the grant after its acknowledgement. A prepared transport proves
    /// its receiver again once this read has completed.
    fn readback_acknowledged_grant(
        &self,
        scope: &WorkScope<'_>,
        request: R,
        grant: &ReceiverGrant,
        acknowledgement: &SandboxOwnerAcknowledgement,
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

    /// Keep both exchanges of a renewal on the connection of the acknowledged
    /// owner. Return only when the connection's own proof has completed too.
    fn on_pinned_connection<T, F>(
        &self,
        handle: &RuntimeHandle,
        acknowledgement: &SandboxOwnerAcknowledgement,
        renewal: F,
    ) -> impl Future<Output = Result<T, Self::Error>> + Send
    where
        T: Send,
        F: Future<Output = Result<T, Self::Error>> + Send;
}

/// The clock samples of one challenge and the lease that its reply offers.
/// `previous` is the deadline that the caller already holds.
struct ReceiverExchange {
    started: Instant,
    received: Instant,
    previous: Instant,
    lease_ms: u64,
}

impl ReceiverExchange {
    /// The new local deadline, while this sample, the previous deadline and
    /// the grant all still cover the lease.
    // formal: core — Pass the exact offsets from the challenge start to the landed renewal window. | receiver_renewal::renewal_deadline
    fn window(&self, now: Instant, grant_until: Instant) -> Option<Instant> {
        let offset = |sample: Instant| {
            u64::try_from(sample.checked_duration_since(self.started)?.as_nanos()).ok()
        };
        let deadline = renewal_deadline(
            0,
            offset(self.received)?,
            offset(now)?,
            offset(self.previous)?,
            offset(grant_until)?,
            self.lease_ms,
        )?;
        self.started.checked_add(Duration::from_nanos(deadline))
    }

    // formal: core — Check the exact reply against the time that the window leaves at its receipt. | receiver::receiver_challenge_admission
    fn admits(
        &self,
        owner: &SandboxTransportOwner,
        challenge: &SandboxOwnerChallenge,
        grant_until: Instant,
    ) -> ChallengeAdmission {
        receiver_challenge_admission(ReceiverChallenge {
            requested_owner: owner_token(owner),
            echoed_owner: owner_token(&challenge.owner),
            nonce: &challenge.nonce,
            advertised_lease_ms: challenge.valid_for_ms,
            required_lease_ms: self.lease_ms,
            // The window already bounds the grant by the local deadline.
            local_remaining_ns: None,
            grant_headroom_ns: self.remaining(self.received, grant_until),
        })
    }

    /// Carry the observed grant with its window. The clock is read only for an
    /// observed grant, and one sample decides the window and its time left.
    // formal: core — Give the time that the window leaves at this sample to the readback rule. | receiver::receiver_readback_plan
    fn readback(
        &self,
        observed: Option<Instant>,
        clock: impl FnOnce() -> Instant,
    ) -> ReceiverReadbackPlan<(Instant, Option<Instant>)> {
        receiver_readback_plan(
            observed.map(|until| {
                let now = clock();
                ((until, self.window(now, until)), self.remaining(now, until))
            }),
            None,
        )
    }

    /// Zero exactly when the window refuses, because an open window ends after `now`.
    // formal: core — Measure the open window from this sample. | receiver_renewal::renewal_deadline
    fn remaining(&self, now: Instant, grant_until: Instant) -> u128 {
        self.window(now, grant_until)
            .map_or(0, |until| until.saturating_duration_since(now).as_nanos())
    }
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
    let startup_receiver = port.startup_opt_in(request, remaining_ms(grant.until, started));
    if port.holds_prepared_receiver() {
        let earliest = ReceiverExchange {
            started,
            received: started,
            previous: deadline,
            lease_ms: SANDBOX_RECEIVER_LEASE_MS,
        };
        if earliest.window(started, grant.until).is_none() {
            return Ok(None);
        }
    }
    if !receiver_window_live(grant.until.saturating_duration_since(started).as_nanos()) {
        tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "grant_already_expired", "Sandbox receiver custody confirmation deferred");
        return Ok(None);
    }
    let owner = target.owner();
    let challenge = tokio::time::timeout_at(
        confirmation_deadline(grant.until, deadline),
        port.challenge(&target.handle, &owner, startup_receiver),
    )
    .await
    .map_err(|_| port.custody_timeout())??;
    let received = Instant::now();
    let Some(lease) = sandbox_receiver_offer(startup_receiver, challenge.valid_for_ms) else {
        return Ok(None);
    };
    let receiver_lease_ms = lease.millis();
    let exchange = ReceiverExchange {
        started,
        received,
        previous: deadline,
        lease_ms: receiver_lease_ms,
    };
    match exchange.admits(&owner, &challenge, grant.until) {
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
                receiver_lease_ms,
                reason = "challenge_window_refused",
                "Sandbox receiver custody confirmation deferred"
            );
            return Ok(None);
        }
        ChallengeAdmission::Admit => {}
    }
    let Some(valid_until) = exchange.window(received, grant.until) else {
        return Ok(None);
    };
    let confirmation = SandboxOwnerConfirmation {
        owner,
        nonce: challenge.nonce,
    };
    let acknowledgement = tokio::time::timeout_at(confirmation_deadline(valid_until, deadline), async {
        match exchange.readback(port.readback_grant(scope, request, &grant).await?, Instant::now) {
            ReceiverReadbackPlan::Missing => {
                tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "pre_confirm_grant_missing", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            ReceiverReadbackPlan::Refuse((proved_until, _)) => {
                tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, proved_remaining_ms = proved_until.saturating_duration_since(received).as_millis() as u64, receiver_lease_ms, reason = "pre_confirm_window_refused", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            ReceiverReadbackPlan::Grant((proved_until, _)) => port.arm_confirmation(confirmation_deadline(
                confirmation_deadline(valid_until, deadline),
                proved_until,
            )),
        }
        let acknowledgement = port
            .acknowledge(&target.handle, &confirmation)
            .await?;
        if !receiver_owner_echo_matches(owner_token(&confirmation.owner), owner_token(&acknowledgement.owner)) {
            tracing::warn!(target: "cma::agent_manager::takeover", %sandbox_id, member = scope.member_instance_id, owner_epoch = target.epoch, reason = "acknowledgement_owner_mismatch", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        match exchange.readback(
            port.readback_acknowledged_grant(scope, request, &grant, &acknowledgement).await?,
            Instant::now,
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
            lease,
        },
        grant,
    }))
}

/// Refresh the installed lease of an exact grant before its previous deadline,
/// `grant.until`. The Store supplies a fresh grant deadline for the extension
/// and for the final readback. The runtime starts its lease between the
/// dispatch of the challenge and its reply.
// formal: core — Extend the live grant before the pinned challenge, then sample the window only after both exchanges and the connection proof. | store and transport ports | The Store extends the grant before the challenge and reads it again after the acknowledgement. The grant is compared only before the deadline; otherwise a no is passed forward and the rule decides from both parts. Also decided by receiver::receiver_refresh_may_start. | receiver::receiver_readback_plan
pub async fn refresh_receiver<P, R>(
    port: &P,
    scope: &WorkScope<'_>,
    request: R,
    grant: &ReceiverGrant,
    lease: SandboxReceiverLease,
) -> Result<Option<Instant>, P::Error>
where
    P: ReceiverConfirmationPort<R>,
    R: Copy + Send + Sync,
{
    let target = &grant.target;
    let previous = grant.until;
    let remaining = previous.saturating_duration_since(Instant::now()).as_nanos();
    // At its previous deadline the grant is not even compared again.
    let granted = receiver_window_live(remaining) && port.grant_matches(scope, request, grant);
    if !receiver_refresh_may_start(remaining, granted) {
        return Ok(None);
    }
    let owner = target.owner();
    let acknowledged = SandboxOwnerAcknowledgement {
        owner: owner.clone(),
    };
    let renewal = async move {
        // Preproof: the same-epoch grant is still live, and extended.
        let Some(granted_until) = port.extend_grant(scope, request, grant).await? else {
            return Ok(None);
        };
        let started = Instant::now();
        let Some(startup_receiver) = pinned_renewal_challenge(
            lease,
            port.startup_eligible(request),
            remaining_ms(granted_until, started),
            P::STARTUP_REFRESH_MS,
        ) else {
            return Ok(None);
        };
        let challenge = port
            .challenge(&target.handle, &owner, startup_receiver)
            .await?;
        let received = Instant::now();
        if !accepts_pinned_receiver_offer(startup_receiver, challenge.valid_for_ms, lease) {
            return Err(port.offer_conflict());
        }
        let exchange = ReceiverExchange {
            started,
            received,
            previous,
            lease_ms: lease.millis(),
        };
        if exchange.admits(&owner, &challenge, granted_until) != ChallengeAdmission::Admit {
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
        let observed = port.readback_grant(scope, request, grant).await?;
        Ok(Some((exchange, observed)))
    };
    let finished = tokio::time::timeout_at(
        previous,
        port.on_pinned_connection(&target.handle, &acknowledged, renewal),
    )
    .await
    .map_err(|_| port.custody_timeout())??;
    let Some((exchange, observed)) = finished else {
        return Ok(None);
    };
    Ok(match exchange.readback(observed, Instant::now) {
        ReceiverReadbackPlan::Grant((_, window)) => window,
        ReceiverReadbackPlan::Missing | ReceiverReadbackPlan::Refuse(_) => None,
    })
}

// formal: no decision — Convert the time that a grant has left to whole milliseconds.
fn remaining_ms(until: Instant, now: Instant) -> u64 {
    u64::try_from(until.saturating_duration_since(now).as_millis()).unwrap_or(u64::MAX)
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
