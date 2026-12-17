//! Persist exact delivery receipts before acknowledging a provider cursor.
use super::{
    answer_dispatch::AnswerDispatch,
    answer_identity::FrameOperation,
    delivery_state::DeliveryStatus,
    dispatcher::{admission_error, current_target},
    storage,
    tool_reply_store::{ReplyClaim, ReplyStore},
    ExecutionError, FrozenTurn, Lease, ReplayEffect, RoutedDelivery, ToolReplyStatus,
};
use crate::delivery::{
    intents::{DeliveryOutcome, IntentReceipt, ReplySource},
    retained_receipt::{StoredReceipt, INLINE_LIMIT},
};

use crate::{
    ingress::routing_store::{AdmittedPlan, EventIdentity, StoredTarget},
    providers::{OutputItem, RecoveryEvent, ResponsesEvent},
    telemetry::external_outcome::{Attempt, AttemptResult, Observation, Scope, Stage},
    turns::observer::{DeliveryStep, Destination},
};

pub(super) fn reply_source(
    frame: &RecoveryEvent,
    answer_response_id: Option<&str>,
) -> (ReplySource, Option<String>) {
    if matches!(
        frame.event,
        ResponsesEvent::Failed { .. } | ResponsesEvent::Incomplete { .. }
    ) {
        (ReplySource::Failure, None)
    } else {
        (ReplySource::Stream, answer_response_id.map(str::to_owned))
    }
}

pub(super) fn answer_response_id<'a>(
    frame: &'a RecoveryEvent,
    effect: &ReplayEffect,
) -> Option<&'a str> {
    let ReplayEffect::Reply(message) = effect else {
        return None;
    };
    (matches!(
        frame.event,
        ResponsesEvent::Completed { .. }
            | ResponsesEvent::OutputTextDone { .. }
            | ResponsesEvent::OutputItemDone {
                item: OutputItem::Message { .. },
                ..
            }
    ) && message
        .text
        .as_ref()
        .is_some_and(|text| !text.trim().is_empty()))
    .then_some(frame.response_id.as_str())
}

impl RoutedDelivery {
    pub(super) async fn reconcile_automatic_receipt(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        operation: &FrameOperation,
    ) -> Result<DeliveryStatus, ExecutionError> {
        let scope = Scope {
            stage: Stage::Delivery,
            operation: &operation.id,
            target: &target.id,
            admitted_at: plan.admitted_at,
        };
        self.journal
            .observe_external(&scope, Observation::ReadingReceipt, None);
        let result = self
            .recover_automatic_receipt(plan, target, lease, operation)
            .await;
        let result = match result {
            Ok(None) => self
                .record(lease, DeliveryStatus::Unknown)
                .await
                .map(|()| None),
            result => result,
        };
        let (observation, outcome) = match &result {
            Ok(Some(DeliveryStatus::Settled {
                receipt: Some(receipt),
            })) if receipt.requires_reconciliation() => {
                (Observation::ReceiptUnconfirmed, AttemptResult::StillUnknown)
            }
            Ok(Some(DeliveryStatus::Settled {
                receipt: Some(receipt),
            })) => (
                if matches!(receipt.delivery, DeliveryOutcome::Confirmed { .. }) {
                    Observation::Confirmed
                } else {
                    Observation::Rejected
                },
                AttemptResult::Recovered,
            ),
            Ok(Some(DeliveryStatus::Partial { .. })) => {
                (Observation::Partial, AttemptResult::StillUnknown)
            }
            Ok(Some(_)) => (Observation::ReceiptUnconfirmed, AttemptResult::StillUnknown),
            Ok(None) => (Observation::ReceiptMissing, AttemptResult::StillUnknown),
            Err(ExecutionError::Unavailable | ExecutionError::Uncertain) => {
                (Observation::StorageUnavailable, AttemptResult::Unavailable)
            }
            Err(_) => (Observation::RecoveryRefused, AttemptResult::Refused),
        };
        self.journal
            .observe_external(&scope, observation, Some(Attempt::ReadReceipt(outcome)));
        result.map(|status| status.unwrap_or(DeliveryStatus::Unknown))
    }

    async fn recover_automatic_receipt(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        operation: &FrameOperation,
    ) -> Result<Option<DeliveryStatus>, ExecutionError> {
        let store = ReplyStore(self.journal.clone(), lease.partition.clone());
        let Some(stored) = operation.recover(&store, plan, target).await? else {
            return Ok(None);
        };
        let receipts = self.journal.receipts(
            &operation.id,
            &lease.state.owner,
            lease.state.retained_until,
        );
        let mut receipt = receipts
            .load(&stored)
            .await
            .map_err(|_| ExecutionError::Unavailable)?;
        let stored = match normalize_partial_refusal(&receipt) {
            Some(normalized) => {
                receipt = normalized;
                receipts
                    .retain(&receipt)
                    .await
                    .map_err(|_| ExecutionError::Unavailable)?
            }
            None => stored,
        };
        // The reply guard can settle before the cursor checkpoint is written.
        // The operation already binds the target, response and exact effect.
        let status = receipt_status(Some(stored), Some(&receipt));
        self.record(lease, status.clone()).await?;
        Ok(Some(status))
    }

    pub(super) async fn observe_replayed_answer(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        body: &FrozenTurn,
        response_id: &str,
        receipt: &IntentReceipt,
    ) {
        if !matches!(&receipt.delivery, DeliveryOutcome::Confirmed { platform_message_id: Some(id) } if !id.is_empty())
        {
            return;
        }
        let event = super::model::delivery_event(plan, target);
        let default = body.delivery.default_destination.as_ref();
        let change = crate::activity::facts::delivery(
            target.launch.consumer.as_str(),
            DeliveryStep::Answer,
            &receipt.delivery,
            if default.is_some() {
                Destination::Default
            } else {
                Destination::Origin
            },
            &event.reply,
            default,
        )
        .join_retained_answer(response_id);
        self.journal.observe(&plan.identity, change).await;
    }

    pub(super) async fn retained_reply_observation(
        &self,
        identity: &EventIdentity,
        target_id: &str,
        reconcile: Option<&Lease>,
    ) -> Result<(ToolReplyStatus, Option<i64>), ExecutionError> {
        let plan = self
            .plans
            .load(identity)
            .await
            .map_err(admission_error)?
            .ok_or(ExecutionError::Invalid)?;
        let target = plan
            .targets
            .iter()
            .find(|target| target.id == target_id)
            .ok_or(ExecutionError::Invalid)?;
        if let Some(lease) = reconcile {
            let status = ReplyStore(self.journal.clone(), lease.partition.clone())
                .status(&plan, target)
                .await?;
            return Ok((status, None));
        }
        ReplyStore(self.journal.clone(), None)
            .observation(&plan, target)
            .await
    }

    pub async fn tool_reply_status(
        &self,
        identity: &EventIdentity,
        target_id: &str,
        lease: &Lease,
        body: &FrozenTurn,
    ) -> Result<ToolReplyStatus, ExecutionError> {
        let plan = self
            .plans
            .load(identity)
            .await
            .map_err(admission_error)?
            .ok_or(ExecutionError::Invalid)?;
        let target = plan
            .targets
            .iter()
            .find(|target| target.id == target_id)
            .ok_or(ExecutionError::Invalid)?;
        if lease.state.id != target.id
            || lease.state.root != plan.admission_id
            || lease.state.owner != plan.identity.owner
            || lease.state.request_hash != plan.request_hash
        {
            return Err(ExecutionError::Invalid);
        }
        self.journal.guard(lease).await?;
        body.validate_settlement(&plan, target, &self.journal.keys, (self.journal.clock)())?;
        current_target(self.authority.as_ref(), &plan, target).await?;
        let status = ReplyStore(self.journal.clone(), lease.partition.clone())
            .status(&plan, target)
            .await?;
        self.journal.guard(lease).await?;
        Ok(status)
    }

    pub(super) async fn record_receipt(
        &self,
        lease: &mut Lease,
        operation: &str,
        automatic: Option<&ReplyClaim>,
        receipt: &mut Option<IntentReceipt>,
        dispatch: AnswerDispatch,
    ) -> Result<bool, ExecutionError> {
        if let Some(normalized) = receipt.as_ref().and_then(normalize_partial_refusal) {
            *receipt = Some(normalized);
        }
        let stored = match (automatic, receipt.as_ref()) {
            (Some(claim), Some(current)) => {
                let store = ReplyStore(self.journal.clone(), lease.partition.clone());
                if claim.is_accepted_answer() {
                    let (effective, stored) =
                        store.finish_deferred(claim, current, dispatch).await?;
                    *receipt = Some(effective);
                    Some(stored)
                } else {
                    Some(store.finish_observed(claim, current, dispatch).await?)
                }
            }
            (None, Some(current)) => Some(
                self.journal
                    .receipts(operation, &lease.state.owner, lease.state.retained_until)
                    .retain(current)
                    .await
                    .map_err(|_| ExecutionError::Unavailable)?,
            ),
            (_, None) => None,
        };
        let status = receipt_status(stored, receipt.as_ref());
        let settled = status.settled();
        self.record(lease, status).await?;
        Ok(settled)
    }

    pub(super) async fn persist_frame_receipt(
        &self,
        lease: &mut Lease,
        scope: &Scope<'_>,
        automatic: Option<&ReplyClaim>,
        receipt: &mut Option<IntentReceipt>,
        dispatch: AnswerDispatch,
    ) -> Result<bool, ExecutionError> {
        let result = super::live_scope::receipt(self.record_receipt(
            lease,
            scope.operation,
            automatic,
            receipt,
            dispatch,
        ))
        .await;
        if let Some(receipt) = receipt.as_ref() {
            crate::telemetry::routed_turn::delivery_outcome(&receipt.delivery);
        }
        if dispatch == AnswerDispatch::Attempted {
            let observation = match &result {
                Err(ExecutionError::Unavailable | ExecutionError::Uncertain) => {
                    Some(Observation::WriteUnconfirmed)
                }
                Err(
                    ExecutionError::LostLease
                    | ExecutionError::AuthorityChanged
                    | ExecutionError::Corrupt,
                ) => Some(Observation::RecoveryRefused),
                Ok(false) => match lease
                    .state
                    .delivery
                    .as_ref()
                    .map(|checkpoint| &checkpoint.status)
                {
                    Some(DeliveryStatus::Partial { .. }) => Some(Observation::Partial),
                    _ => Some(Observation::ReceiptUnconfirmed),
                },
                _ => None,
            };
            if let Some(observation) = observation {
                self.journal.observe_external(scope, observation, None);
            }
        }
        result
    }
}

fn normalize_partial_refusal(receipt: &IntentReceipt) -> Option<IntentReceipt> {
    if receipt.message_parts.is_empty()
        || matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. } | DeliveryOutcome::Unknown { .. }
        )
    {
        return None;
    }
    // Older checkpoint readers accept Unknown for an incomplete multipart send.
    let mut normalized = receipt.clone();
    normalized.delivery = DeliveryOutcome::Unknown {
        reason: "partial_delivery".into(),
    };
    Some(normalized)
}

fn receipt_status(
    stored: Option<StoredReceipt>,
    receipt: Option<&IntentReceipt>,
) -> DeliveryStatus {
    let unresolved = stored
        .as_ref()
        .is_some_and(StoredReceipt::requires_reconciliation)
        || receipt.is_some_and(|value| {
            value.message_parts.is_empty()
                && storage::bytes(value).map_or(true, |bytes| bytes.len() > INLINE_LIMIT)
        });
    if !unresolved {
        return DeliveryStatus::Settled { receipt: stored };
    }
    match stored.filter(StoredReceipt::has_parts) {
        Some(receipt) => DeliveryStatus::Partial { receipt },
        None => DeliveryStatus::Unknown,
    }
}
