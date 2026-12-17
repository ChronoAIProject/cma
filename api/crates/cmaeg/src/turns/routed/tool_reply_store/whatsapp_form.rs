//! Bridge retained native WhatsApp form receipts into shared routed reply custody.
use super::*;
use crate::{
    ingress::routing_store::PlanStore,
    interactions::whatsapp_flow::{slot_for, Phase as FormPhase},
    turns::routed::{
        answer_dispatch::AnswerDispatch, model::delivery_event,
        tool_replies::resolve_binding_target,
    },
    whatsapp::forms::service::receipt as form_receipt,
};
use cmaeg_core::{message::OutboundMessage, seal::ReplyAddress};

pub(in crate::turns::routed) fn form_reply_keys(
    target: &str,
    selector: &str,
    key_hash: &str,
    msg: &OutboundMessage,
) -> Result<(String, String), ExecutionError> {
    let op = storage::hash(&storage::bytes(&(
        "whatsapp-form-reply-v1",
        target,
        selector,
    ))?);
    let content = storage::hash(&storage::bytes(&(
        "whatsapp-form-content-v1",
        target,
        selector,
        key_hash,
        msg,
    ))?);
    Ok((op, content))
}

fn card_io<T>(res: Result<T, crate::interactions::Error>) -> Result<Option<T>, ExecutionError> {
    match res {
        Ok(value) => Ok(Some(value)),
        Err(crate::interactions::Error::Unavailable) => Err(ExecutionError::Unavailable),
        Err(crate::interactions::Error::Denied) => Ok(None),
    }
}

fn phase_key(phase: &FormPhase) -> Option<&str> {
    match phase {
        FormPhase::MessageAttempted { key, .. }
        | FormPhase::ConfirmedUnbound { key, .. }
        | FormPhase::Bound { key, .. }
        | FormPhase::Declined { key, .. } => Some(key.as_str()),
        FormPhase::Prepared => None,
    }
}

impl ReplyStore {
    /// Reconcile a routed or legacy WhatsApp form card into the shared reply guard.
    /// Prepared, MessageAttempted, and unreadable deterministic-slot records remain fail-closed.
    pub(super) async fn reconcile_whatsapp_form(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        record: &mut Record,
        persist: bool,
    ) -> Result<(), ExecutionError> {
        let Some(cards) = &self.0.whatsapp_flow_cards else {
            return Ok(());
        };
        let expected = delivery_event(plan, target);
        if !matches!(expected.reply, ReplyAddress::Whatsapp { .. }) {
            return Ok(());
        }
        let slot = slot_for(&plan.identity.owner, &expected);
        let Some((mut card, version)) = (match cards.load_whatsapp_flow_slot(&slot).await {
            Ok(card) => card,
            Err(crate::interactions::Error::Unavailable) => {
                return Err(ExecutionError::Unavailable)
            }
            Err(crate::interactions::Error::Denied) => {
                record.form_flags.external_unknown = true;
                return Ok(());
            }
        }) else {
            return Ok(());
        };
        let Some(flow) = card.native_whatsapp_flow.as_ref() else {
            record.form_flags.external_unknown = true;
            return Ok(());
        };
        if card.owner != plan.identity.owner
            || card.consumer != target.launch.event.consumer
            || flow.original != expected
            || flow.owner.consumer != target.launch.event.consumer
        {
            record.form_flags.external_unknown = true;
            return Ok(());
        }
        if card.superseded {
            return Ok(());
        }
        let Some(key_hash) = phase_key(&flow.phase) else {
            return Ok(());
        };
        let (op, content) =
            form_reply_keys(&target.id, &flow.preparation_ref, key_hash, &card.message)?;
        let tracked = record.operation_keys.contains(&op);
        let unsettled = record.tool.as_ref().is_some_and(|a| {
            a.receipt.is_none()
                && a.operation == op
                && a.content_hash.as_deref() == Some(content.as_str())
        });
        match &flow.phase {
            FormPhase::Prepared => return Ok(()),
            FormPhase::MessageAttempted { .. } => {
                if !tracked {
                    record.form_flags.external_unknown = true;
                }
                return Ok(());
            }
            FormPhase::Declined { .. } if !tracked => return Ok(()),
            FormPhase::ConfirmedUnbound { .. } if !persist => {
                if !tracked {
                    record.form_flags.external_unknown = true;
                }
                return Ok(());
            }
            FormPhase::ConfirmedUnbound { .. } => {
                if card_io(cards.bind_whatsapp_flow(&mut card, version).await)?.is_none() {
                    if !tracked {
                        record.form_flags.external_unknown = true;
                    }
                    return Ok(());
                }
            }
            FormPhase::Bound { receipt, .. } => {
                if card_io(
                    cards
                        .verify_whatsapp_flow_bound_receipt(&card, receipt)
                        .await,
                )?
                .is_none()
                {
                    if !tracked {
                        record.form_flags.external_unknown = true;
                    }
                    return Ok(());
                }
            }
            FormPhase::Declined { .. } => {}
        }
        let confirmed = matches!(
            card.native_whatsapp_flow.as_ref().map(|f| &f.phase),
            Some(FormPhase::Bound { .. })
        );
        let receipt = form_receipt(&card).map_err(|_| ExecutionError::Corrupt)?;
        if !matches!(
            (confirmed, &receipt.delivery),
            (true, DeliveryOutcome::Confirmed { .. }) | (false, DeliveryOutcome::Rejected { .. })
        ) {
            return Err(ExecutionError::Corrupt);
        }
        if unsettled {
            if persist {
                let (mut saved, _, _) = self
                    .settle_inner(None, record, &receipt, AnswerDispatch::Indeterminate, false)
                    .await?;
                saved.form_flags.confirmed_whatsapp_form |= confirmed;
                *record = saved;
            } else {
                record.confirmed_tool |= confirmed;
                record.form_flags.confirmed_whatsapp_form |= confirmed;
                record.tool.as_mut().unwrap().receipt = Some(StoredReceipt::Inline(receipt));
            }
        } else {
            record.confirmed_tool |= confirmed;
            record.form_flags.confirmed_whatsapp_form |= confirmed;
        }
        if persist
            && card.whatsapp_flow_reply_pending
            && (!tracked
                || record
                    .tool
                    .as_ref()
                    .is_none_or(|a| a.operation != op || a.receipt.is_some()))
        {
            let _ = cards.clear_whatsapp_flow_reply_pending(&card.id).await;
        }
        Ok(())
    }
}

/// Fenced background bridge for a recovered WhatsApp form card.
pub(in crate::turns::routed) async fn reconcile_card(
    plans: &PlanStore,
    journal: &Journal,
    card_id: &str,
) -> Result<(), ExecutionError> {
    let Some(cards) = &journal.whatsapp_flow_cards else {
        return Ok(());
    };
    let Some((card, _)) = card_io(cards.load_whatsapp_flow(card_id).await)? else {
        return Ok(());
    };
    let Some(flow) = card.native_whatsapp_flow.as_ref().filter(|f| {
        matches!(
            f.phase,
            FormPhase::ConfirmedUnbound { .. }
                | FormPhase::Bound { .. }
                | FormPhase::Declined { .. }
        )
    }) else {
        return Ok(());
    };
    let Some((plan, target)) =
        resolve_binding_target(plans, journal, &flow.original, false).await?
    else {
        return Ok(());
    };
    if card.owner != plan.identity.owner {
        return Ok(());
    }
    let partition = match journal.capture_partition(&plan, &target).await {
        Ok(partition) => partition,
        Err(ExecutionError::Busy | ExecutionError::LostLease) => return Ok(()),
        Err(error) => return Err(error),
    };
    ReplyStore(journal.clone(), partition)
        .load_reconciled(&plan, &target)
        .await
        .map(|_| ())
}
