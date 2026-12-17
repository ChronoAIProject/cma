//! Failure notices retain their own receipt without inventing provider replay events.
use super::{Dispatcher, ExecutionError};
use crate::{
    delivery::{
        durable::receipt_for,
        intents::{DeliveryOutcome, ReplySource},
        wire_keys::WireIdentity,
    },
    ingress::routing_store::{AdmittedPlan, StoredTarget},
    turns::routed::{
        delivery_gate::{CancelSend, DeliveryGate, SEND_WINDOW},
        live_scope::{self, Capture, Scope},
        model::delivery_event,
        storage,
        tool_reply_gate::{CancelReply, ReplyGate},
        tool_reply_store::{Admission, Kind, ReplyStore},
        DefaultDestination, Lease, Phase,
    },
};
use cmaeg_core::{channel::ReplyChoice, message::OutboundMessage, seal::ReplyAddress};

impl Dispatcher {
    pub(in crate::turns::routed) async fn deliver_terminal_notice(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        code: &str,
    ) -> Result<(), ExecutionError> {
        let Some(notice) = &self.acknowledgement else {
            return Ok(());
        };
        let proved =
            matches!(&lease.state.phase, Phase::Refused { code: refused } if refused == code);
        let deadline = code == "turn_timeout"
            && lease.state.timed_out
            && matches!(
                lease.state.phase,
                Phase::Pending | Phase::Prepared | Phase::Accepted { .. }
            );
        if (!proved && !deadline)
            || target.launch.event.expires_at <= (self.journal.clock)()
            || lease.state.delivery.as_ref().is_some_and(|checkpoint| {
                (deadline && checkpoint.terminal && checkpoint.status.settled())
                    || matches!(
                        checkpoint.status,
                        crate::turns::routed::DeliveryStatus::Intent
                            | crate::turns::routed::DeliveryStatus::Unknown
                            | crate::turns::routed::DeliveryStatus::Partial { .. }
                    )
            })
        {
            return Ok(());
        }
        self.journal.guard(lease).await?;
        let current = self.current(plan, target).await?;
        let destination = if lease.state.body.is_some() {
            let body = self.journal.body(lease).await?;
            body.validate(plan, target, &self.journal.keys, (self.journal.clock)())?;
            body.delivery.default_destination
        } else {
            match current
                .definition
                .consumer(Some(&target.launch.consumer))
                .ok_or(ExecutionError::AuthorityChanged)?
                .reply
                .destination
            {
                ReplyChoice::Origin => None,
                ReplyChoice::Default => Some(
                    DefaultDestination::capture(&current)
                        .ok_or(ExecutionError::AuthorityChanged)?,
                ),
            }
        };
        if destination
            .as_ref()
            .is_some_and(|destination| !destination.authorized(&current))
        {
            return Err(ExecutionError::AuthorityChanged);
        }
        let event = delivery_event(plan, target);
        if destination.is_none()
            && matches!(event.reply, ReplyAddress::None | ReplyAddress::Sync { .. })
        {
            return Ok(());
        }
        let operation = storage::hash(&storage::bytes(&("routed-terminal-notice-v1", &target.id))?);
        let store = ReplyStore(self.journal.clone(), lease.partition.clone());
        // Every retained outcome closes this notice, including a rejected send.
        // An attempted send without a receipt stays Unknown after lease expiry.
        let retained = store.load(plan, target).await?;
        if retained.automatic.as_ref().is_some_and(|attempt| {
            attempt.receipt.as_ref().is_some_and(|receipt| {
                attempt.operation == operation
                    || (deadline && matches!(receipt.delivery, DeliveryOutcome::Confirmed { .. }))
            })
        }) {
            return Ok(());
        }
        let claim = match store
            .admit(plan, target, Kind::Automatic, operation.clone())
            .await?
        {
            Admission::Claimed(claim) => claim,
            Admission::Pending => return Err(ExecutionError::Busy),
            Admission::Replay(_)
            | Admission::Suppressed
            | Admission::Unknown
            | Admission::Closed => {
                return Ok(());
            }
        };
        self.journal.renew(lease).await?;
        let scope = Scope::new(
            self.journal.clone(),
            Capture::execution(lease.clone(), Some(*claim)),
        );
        let gate = DeliveryGate::new(
            self.journal.clone(),
            lease,
            self.authority.clone(),
            plan.clone(),
            target.clone(),
            current.version,
            destination.clone(),
        )
        .with_scope(scope.clone());
        let cancel = CancelSend(gate.clone());
        let reply_gate =
            ReplyGate::automatic(store.clone(), &scope.reply(), gate, event.expires_at)
                .with_scope(scope.clone());
        let cancel_reply = CancelReply(reply_gate.clone());
        let message = OutboundMessage {
            text: Some(notice.failure_text.clone()),
            thread_reply: matches!(
                event.reply,
                ReplyAddress::NyxidRelay {
                    thread_reply: true,
                    ..
                }
            ),
            blocks: vec![],
            reply_to: None,
            structured_content: None,
            reply_with_received_sticker: false,
            clear_native_attachments: false,
            native_media_update: None,
            native_attachments: vec![],
            whatsapp_template: None,
        };
        let send = notice.delivery.reply_for_response(
            current,
            event,
            message,
            reply_gate,
            destination.map(|destination| (destination, operation.clone())),
            (ReplySource::Failure, None),
            Some(WireIdentity::new(operation, Some(plan.admitted_at))),
        );
        let result = scope
            .run("terminal_notice", tokio::time::timeout(SEND_WINDOW, send))
            .await;
        *lease = scope.execution();
        let receipt = result?.unwrap_or_else(|_| {
            receipt_for(DeliveryOutcome::Unknown {
                reason: "delivery_deadline".into(),
            })
        });
        let dispatch = cancel.0.close_dispatch();
        drop(cancel_reply);
        drop(cancel);
        live_scope::receipt(store.finish_observed(&scope.reply(), &receipt, dispatch)).await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "terminal_notice_tests.rs"]
mod tests;
