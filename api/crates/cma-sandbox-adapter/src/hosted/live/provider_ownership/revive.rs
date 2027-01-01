use super::*;
use crate::agent_sandbox::native::RuntimePermit;
use crate::wire::v4::RuntimeIdentity;
use crate::receiver_renewal::{
    advances_revive_receiver, authorizes_prepared_revive_send, matches_prepared_revive_streams,
    matches_renewal_pod, prepared_revive_poll_allowed, ReviveReceiverStage,
};
use native_pool::NativeHttpLane::{Control, Ownership};
use std::task::Poll;

/// Exclusive Exec checkouts bound to one admitted Revive successor.
pub struct PreparedReviveReceiver {
    transport: ProviderHostedControlTransport,
    handle: RuntimeHandle,
    receiver: RuntimeIdentity,
    endpoint: RuntimeEndpoint,
    ownership: Option<(NativeLease, RuntimePermit)>,
    control: Option<NativeLease>,
    challenge: Option<Box<PinnedChallenge>>,
    acknowledged: Option<(SandboxOwnerAcknowledgement, Box<PinnedChallenge>)>,
    confirm_until: Option<tokio::time::Instant>,
    send_until: Option<tokio::time::Instant>,
    placement: Option<Box<dyn Fn() -> bool + Send>>,
    _renewal: cache::OwnershipRenewalGuard,
    _preparation: cache::RevivePreparationGuard,
    stage: ReviveReceiverStage,
}

tokio::task_local! {
    static REVIVE: RefCell<PreparedReviveReceiver>;
}

/// Whether this attempt holds its admitted Revive transport.
pub fn has_prepared_revive_receiver() -> bool {
    REVIVE.try_with(|_| ()).is_ok()
}

/// Limit the prepared Confirm to the observed grant, placement and local lease.
pub fn arm_prepared_revive_confirm(until: tokio::time::Instant) {
    let _ = REVIVE.try_with(|attempt| attempt.borrow_mut().confirm_until = Some(until));
}

/// Bind the operation's live placement check to both mutating sends.
pub fn bind_prepared_revive_placement(placement: impl Fn() -> bool + Send + 'static) {
    let _ = REVIVE.try_with(|attempt| attempt.borrow_mut().placement = Some(Box::new(placement)));
}

/// Bind the lease deadline to the next prepared Reopen send.
pub fn arm_prepared_revive_send(until: tokio::time::Instant) {
    let _ = REVIVE.try_with(|attempt| attempt.borrow_mut().send_until = Some(until));
}

impl PreparedReviveReceiver {
    /// Hold both checkouts while custody qualifies and sends the admitted operation.
    // formal: blocked — Async scope owns each checkout across the proved revive receiver order. | receiver_renewal::advances_revive_receiver
    pub async fn run<F: Future>(self, operation: F) -> F::Output {
        REVIVE.scope(RefCell::new(self), operation).await
    }

    /// If local dispatch queues before reaching the checked-out stream, end
    /// this attempt so a retry redoes its Pod and durable proofs.
    // formal: blocked — Observe a future's readiness before the proved Reopen send transition. | receiver_renewal::advances_revive_receiver
    pub async fn send<T>(effect: impl Future<Output = crate::Result<T>>) -> crate::Result<T> {
        let mut effect = std::pin::pin!(effect);
        std::future::poll_fn(|cx| match effect.as_mut().poll(cx) {
            Poll::Pending
                if REVIVE
                    .try_with(|attempt| !prepared_revive_poll_allowed(attempt.borrow().stage, true))
                    .unwrap_or(false) =>
            {
                Poll::Ready(Err(retry_prepared_reopen()))
            }
            result => result,
        })
        .await
    }

    // formal: blocked — Read the monotonic clock and current placement for authorizes_prepared_revive_send. | hosted::live::provider_transport::native_transport::tests::ownership_contention_tests::pinned_renewal::prepared_revive_refreshes_warm_control_and_refuses_a_replaced_pod
    fn check_send_authority(&self, until: tokio::time::Instant) -> crate::Result<()> {
        let placed = self.placement.as_ref().is_some_and(|placed| placed());
        let remaining = until.saturating_duration_since(tokio::time::Instant::now());
        authorizes_prepared_revive_send(remaining.as_nanos(), placed)
            .then_some(())
            .ok_or(AdapterError::AccessRevoked)
    }

    // formal: blocked — Apply the proved transition to the scoped transport state under its borrow. | receiver_renewal::advances_revive_receiver
    fn advance(&mut self, next: ReviveReceiverStage) -> crate::Result<()> {
        if !advances_revive_receiver(self.stage, next) {
            return Err(AdapterError::AccessRevoked);
        }
        self.stage = next;
        Ok(())
    }
}

impl crate::PreparedReviveScope for PreparedReviveReceiver {
    fn run<'a>(
        self: Box<Self>,
        operation: std::pin::Pin<&'a mut (dyn Future<Output = ()> + Send)>,
    ) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin((*self).run(operation))
    }
}

impl ProviderHostedControlTransport {
    // formal: blocked — Checkout and qualify two exclusive Exec streams before the proved first challenge. | receiver_renewal::advances_revive_receiver
    pub(in crate::hosted::live::provider_transport) async fn prepare_revive_receiver_streams(
        &self,
        handle: &RuntimeHandle,
        receiver: &RuntimeIdentity,
    ) -> crate::Result<Option<PreparedReviveReceiver>> {
        if self.native_transport != NativeRuntimeTransport::KubernetesExec {
            return Ok(None);
        }
        let now = tokio::time::Instant::now();
        let prepare = async {
            let endpoint = self.endpoint_for(handle, Control).await?;
            let (_, binding) = endpoint
                .native_binding()
                .ok_or(AdapterError::AccessRevoked)?;
            let identity = endpoint
                .native_identity()
                .ok_or(AdapterError::AccessRevoked)?;
            if !matches_prepared_revive_streams(
                &receiver.sandbox_id,
                receiver.generation,
                identity.sandbox_id.as_deref(),
                binding.runtime_generation,
                None,
            ) {
                return Err(AdapterError::AccessRevoked);
            }
            if !native_pool::reusable_binding_for(Control, identity, binding) {
                // An incomplete incarnation must retain the ordinary
                // uncached transport path before the first nonce.
                return Ok(None);
            }
            let class = RuntimeWorkloadClass::Continuity;
            let state = self.state.lock().await;
            let preparation = state.reserve_revive_preparation(handle.clone())?;
            let renewal = state.track_ownership_renewal(handle.clone());
            drop(state);
            let setup = |lane| {
                let endpoint = &endpoint;
                async move {
                    let (mut lease, permit) = self
                        .prepare_native_http(endpoint, (lane, class), false)
                        .await?;
                    drop(permit);
                    lease
                        .connection
                        .as_mut()
                        .ok_or(AdapterError::AccessRevoked)?
                        .sender
                        .ready()
                        .await
                        .map_err(|_| AdapterError::AccessRevoked)?;
                    Ok::<_, AdapterError>(lease)
                }
            };
            let (control, ownership) = tokio::try_join!(setup(Control), setup(Ownership))?;
            if !matches_prepared_revive_streams(
                &receiver.sandbox_id,
                receiver.generation,
                ownership.slot.identity.sandbox_id.as_deref(),
                ownership.slot.binding.runtime_generation,
                Some((ownership.slot.physical_id(), control.slot.physical_id())),
            ) {
                return Err(AdapterError::AccessRevoked);
            }
            // Both opens are complete. A wait for capacity occurs before the
            // durable grant is read and before the first challenge starts.
            let permit = self.runtime_capacity.acquire_request(class).await?;
            self.prove_renewal_pod(&endpoint, &control.slot).await?;
            self.check_revive_slots(handle, &ownership.slot, &control.slot)?;
            Ok(Some(PreparedReviveReceiver {
                transport: self.clone(),
                handle: handle.clone(),
                receiver: receiver.clone(),
                endpoint,
                ownership: Some((ownership, permit)),
                control: Some(control),
                challenge: None,
                acknowledged: None,
                confirm_until: None,
                send_until: None,
                placement: None,
                _renewal: renewal,
                _preparation: preparation,
                stage: ReviveReceiverStage::Prepared,
            }))
        };
        tokio::time::timeout_at(now + CONNECT_DEADLINE, prepare)
            .await
            .map_err(|_| {
                AdapterError::Unavailable("Revive receiver preparation timed out".into())
            })?
    }

    // formal: blocked — Compare both live pool slots under the transport lock before the proved send. | receiver_renewal::advances_revive_receiver
    fn check_revive_slots(
        &self,
        handle: &RuntimeHandle,
        ownership: &Arc<NativeHttpSlot>,
        control: &Arc<NativeHttpSlot>,
    ) -> crate::Result<()> {
        let state = self
            .state
            .try_lock()
            .map_err(|_| AdapterError::AccessRevoked)?;
        for (lane, expected) in [(Ownership, ownership), (Control, control)] {
            let current = state.native_http.get(&(handle.clone(), lane));
            if !current.is_some_and(|slot| Arc::ptr_eq(slot, expected))
                || *expected.cancellation().borrow()
            {
                return Err(AdapterError::AccessRevoked);
            }
        }
        Ok(())
    }
}

pub(super) fn take_prepared_challenge_stream(
    transport: &ProviderHostedControlTransport,
    handle: &RuntimeHandle,
    owner: &SandboxTransportOwner,
) -> crate::Result<Option<(RuntimeEndpoint, NativeLease, RuntimePermit)>> {
    REVIVE
        .try_with(|attempt| {
            let mut attempt = attempt.borrow_mut();
            let expected = SandboxTransportOwner {
                runtime: attempt.receiver.clone(),
                ..owner.clone()
            };
            if !Arc::ptr_eq(&transport.state, &attempt.transport.state)
                || !matches_renewal_exchange(
                    renewal_receiver(&attempt.handle, &expected),
                    renewal_receiver(handle, owner),
                    None,
                    None,
                )
            {
                return Err(AdapterError::AccessRevoked);
            }
            let (lease, permit) = attempt
                .ownership
                .take()
                .ok_or(AdapterError::AccessRevoked)?;
            let control = attempt
                .control
                .as_ref()
                .ok_or(AdapterError::AccessRevoked)?;
            transport.check_revive_slots(handle, &lease.slot, &control.slot)?;
            Ok(Some((attempt.endpoint.clone(), lease, permit)))
        })
        .unwrap_or(Ok(None))
}

pub(super) fn save_challenge(pin: Box<PinnedChallenge>) -> crate::Result<()> {
    REVIVE.with(|attempt| {
        let mut attempt = attempt.borrow_mut();
        attempt.advance(ReviveReceiverStage::Challenged)?;
        attempt.challenge = Some(pin);
        Ok(())
    })
}

pub(super) fn take_prepared_confirmation(
    transport: &ProviderHostedControlTransport,
    handle: &RuntimeHandle,
    request: &SandboxOwnerConfirmation,
) -> crate::Result<Option<Box<PinnedChallenge>>> {
    REVIVE
        .try_with(|attempt| {
            let mut attempt = attempt.borrow_mut();
            let pin = attempt
                .challenge
                .as_ref()
                .ok_or(AdapterError::AccessRevoked)?;
            if !Arc::ptr_eq(&transport.state, &attempt.transport.state)
                || !matches_renewal_exchange(
                    renewal_receiver(&attempt.handle, &pin.owner),
                    renewal_receiver(handle, &request.owner),
                    Some(pin.nonce.as_str()),
                    Some(request.nonce.as_str()),
                )
            {
                return Err(AdapterError::AccessRevoked);
            }
            let control = attempt
                .control
                .as_ref()
                .ok_or(AdapterError::AccessRevoked)?;
            transport.check_revive_slots(handle, &pin.lease.slot, &control.slot)?;
            Ok(attempt.challenge.take())
        })
        .unwrap_or(Ok(None))
}

pub(super) fn authorize_prepared_confirmation(
    transport: &ProviderHostedControlTransport,
    handle: &RuntimeHandle,
    ownership: &Arc<NativeHttpSlot>,
) -> crate::Result<()> {
    REVIVE.with(|attempt| {
        let mut attempt = attempt.borrow_mut();
        let control = attempt
            .control
            .as_ref()
            .ok_or(AdapterError::AccessRevoked)?;
        transport.check_revive_slots(handle, ownership, &control.slot)?;
        let until = attempt
            .confirm_until
            .take()
            .ok_or(AdapterError::AccessRevoked)?;
        attempt.check_send_authority(until)?;
        attempt.advance(ReviveReceiverStage::ConfirmQualified)
    })
}

pub(super) fn save_acknowledgement(
    acknowledgement: SandboxOwnerAcknowledgement,
    pin: Box<PinnedChallenge>,
) -> crate::Result<()> {
    REVIVE.with(|attempt| {
        let mut attempt = attempt.borrow_mut();
        attempt.advance(ReviveReceiverStage::Acknowledged)?;
        attempt.acknowledged = Some((acknowledgement, pin));
        Ok(())
    })
}

/// Observe the fresh Pod after the post-ACK custody read completes.
// formal: blocked — After the exact ACK, observe the live grant and then the fresh Pod before the proved Reopen transition. | receiver_renewal::advances_revive_receiver
pub async fn qualify_prepared_revive_receiver<T, E>(
    acknowledgement: &SandboxOwnerAcknowledgement,
    grant: impl Future<Output = Result<Option<T>, E>>,
    transport_error: impl Fn(AdapterError) -> E,
) -> Result<Option<T>, E> {
    let Ok(proof) = REVIVE.try_with(|attempt| {
        let mut attempt = attempt.borrow_mut();
        let (ack, ownership) = attempt
            .acknowledged
            .take()
            .ok_or(AdapterError::AccessRevoked)?;
        let control = attempt
            .control
            .as_ref()
            .ok_or(AdapterError::AccessRevoked)?;
        if !matches_renewal_exchange(
            renewal_receiver(&attempt.handle, &ack.owner),
            renewal_receiver(&attempt.handle, &acknowledgement.owner),
            None,
            None,
        ) {
            return Err(AdapterError::AccessRevoked);
        }
        Ok((
            attempt.transport.clone(),
            attempt.handle.clone(),
            attempt.endpoint.clone(),
            ownership,
            control.slot.clone(),
        ))
    }) else {
        return grant.await;
    };
    let (transport, handle, endpoint, ownership, control) = proof.map_err(&transport_error)?;
    let Some(grant) = grant.await? else {
        return Ok(None);
    };
    // Start this lookup only after the durable grant observation completed.
    // A concurrent lookup could return an earlier Pod sample after the grant.
    transport
        .prove_pinned_pod(&endpoint, &control, false)
        .await
        .map_err(&transport_error)?;
    transport
        .check_revive_slots(&handle, &ownership.lease.slot, &control)
        .map_err(&transport_error)?;
    REVIVE
        .with(|attempt| {
            let mut attempt = attempt.borrow_mut();
            attempt.advance(ReviveReceiverStage::Qualified)?;
            attempt.acknowledged = Some((acknowledgement.clone(), ownership));
            Ok(())
        })
        .map_err(transport_error)?;
    Ok(Some(grant))
}

fn matches_revive_endpoint(expected: &RuntimeEndpoint, observed: &RuntimeEndpoint) -> bool {
    let (
        Some((expected_handle, expected_binding)),
        Some(expected_identity),
        Some((observed_handle, observed_binding)),
        Some(observed_identity),
    ) = (
        expected.native_binding(),
        expected.native_identity(),
        observed.native_binding(),
        observed.native_identity(),
    )
    else {
        return false;
    };
    matches_renewal_pod(
        native_pool::renewal_pod(expected_handle, expected_identity, expected_binding),
        native_pool::renewal_pod(observed_handle, observed_identity, observed_binding),
    )
}

fn retry_prepared_reopen() -> AdapterError {
    AdapterError::Unavailable("prepared Revive receiver must be qualified again".into())
}

// formal: blocked — Reopen consumes its qualified Control checkout without opening another stream. | receiver_renewal::advances_revive_receiver
pub(in crate::hosted::live::provider_transport) async fn send_prepared_revive_reopen(
    transport: &ProviderHostedControlTransport,
    endpoint: &RuntimeEndpoint,
    url: &url::Url,
    body: &mut Vec<u8>,
    limit: usize,
) -> crate::Result<Option<(http::StatusCode, Vec<u8>)>> {
    let Ok(checkouts) = REVIVE.try_with(|attempt| {
        let mut attempt = attempt.borrow_mut();
        if !Arc::ptr_eq(&transport.state, &attempt.transport.state)
            || !matches_revive_endpoint(&attempt.endpoint, endpoint)
        {
            return Err(AdapterError::AccessRevoked);
        }
        let owner = crate::hosted::live::sandbox_owner::matching_sandbox_owner(
            &attempt.handle,
            &attempt.receiver,
        )?;
        let (ack, ownership) = attempt
            .acknowledged
            .take()
            .ok_or(AdapterError::AccessRevoked)?;
        let owner = owner.ok_or(AdapterError::AccessRevoked)?;
        if !matches_renewal_exchange(
            renewal_receiver(&attempt.handle, &ack.owner),
            renewal_receiver(&attempt.handle, &owner),
            None,
            None,
        ) {
            return Err(AdapterError::AccessRevoked);
        }
        let control = attempt.control.take().ok_or(AdapterError::AccessRevoked)?;
        transport.check_revive_slots(&attempt.handle, &ownership.lease.slot, &control.slot)?;
        Ok((ownership, control))
    }) else {
        return Ok(None);
    };
    let (ownership, mut control) = checkouts.map_err(|_| retry_prepared_reopen())?;
    let PinnedChallenge { lease, _permit, .. } = *ownership;
    // Make Ownership available to renewal and keep Control exclusive.
    let ownership_slot = lease.slot.clone();
    let control_slot = control.slot.clone();
    lease.recycle().await?;
    let reply = transport
        .native_http_on_checked_out(
            endpoint,
            &mut control,
            url.clone(),
            std::mem::take(body),
            limit,
            false,
            || {
                REVIVE.with(|attempt| {
                    let mut attempt = attempt.borrow_mut();
                    let until = attempt
                        .send_until
                        .take()
                        .ok_or_else(retry_prepared_reopen)?;
                    transport
                        .check_revive_slots(&attempt.handle, &ownership_slot, &control_slot)
                        .map_err(|_| retry_prepared_reopen())?;
                    attempt
                        .check_send_authority(until)
                        .map_err(|_| retry_prepared_reopen())?;
                    attempt
                        .advance(ReviveReceiverStage::Sending)
                        .map_err(|_| retry_prepared_reopen())
                })
            },
        )
        .await?;
    control.recycle().await?;
    Ok(Some(reply))
}
