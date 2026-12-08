//! Persist the reply outcome before releasing its admission barrier.
use super::*;
use crate::turns::routed::answer_dispatch::AnswerDispatch;

impl ReplyStore {
    pub async fn renew(&self, claim: &mut ReplyClaim) -> Result<(), ExecutionError> {
        self.guard(claim).await?;
        let mut next = claim.record.clone();
        let attempt = match claim.kind {
            Kind::Tool => &mut next.tool,
            Kind::Automatic => &mut next.automatic,
        };
        attempt.as_mut().ok_or(ExecutionError::Corrupt)?.until = (self.0.clock)() + 30;
        next.version = self.save_with_partition(&next, &claim.partition).await?;
        claim.record = next;
        Ok(())
    }

    pub async fn guard(&self, claim: &ReplyClaim) -> Result<(), ExecutionError> {
        self.0.guard_partition(&claim.partition).await?;
        if !claim.live_partition() || claim.until() <= (self.0.clock)() {
            return Err(ExecutionError::LostLease);
        }
        let Some((mut stored, version)) = self.0.read::<Record>(&claim.record.id).await? else {
            return Err(ExecutionError::LostLease);
        };
        stored.version = version;
        if stored != claim.record
            || claim.until() <= (self.0.clock)()
            || claim.record.retained_until <= (self.0.clock)()
        {
            return Err(ExecutionError::LostLease);
        }
        Ok(())
    }
    pub async fn finish(
        &self,
        claim: &ReplyClaim,
        receipt: &IntentReceipt,
    ) -> Result<StoredReceipt, ExecutionError> {
        self.finish_observed(claim, receipt, AnswerDispatch::Indeterminate)
            .await
    }

    pub async fn finish_observed(
        &self,
        claim: &ReplyClaim,
        receipt: &IntentReceipt,
        dispatch: AnswerDispatch,
    ) -> Result<StoredReceipt, ExecutionError> {
        self.settle_inner(Some(claim), &claim.record, receipt, dispatch, false)
            .await
            .map(|(_, _, stored)| stored)
    }

    pub async fn finish_deferred(
        &self,
        claim: &ReplyClaim,
        receipt: &IntentReceipt,
        dispatch: AnswerDispatch,
    ) -> Result<(IntentReceipt, StoredReceipt), ExecutionError> {
        self.settle_inner(Some(claim), &claim.record, receipt, dispatch, true)
            .await
            .map(|(_, effective, stored)| (effective, stored))
    }

    pub(super) async fn settle_inner(
        &self,
        claim: Option<&ReplyClaim>,
        record: &Record,
        receipt: &IntentReceipt,
        mut dispatch: AnswerDispatch,
        deferred: bool,
    ) -> Result<(Record, IntentReceipt, StoredReceipt), ExecutionError> {
        let (partition, kind) = match claim {
            Some(c) => (&c.partition, c.kind),
            None => (&self.1, Kind::Tool),
        };
        let guard = || async {
            match claim {
                Some(claim) => self.guard(claim).await,
                None => self.0.guard_partition(partition).await,
            }
        };
        guard().await?;
        let attempt = match kind {
            Kind::Tool => record.tool.as_ref(),
            Kind::Automatic => record.automatic.as_ref(),
        }
        .ok_or(ExecutionError::Corrupt)?;
        let mut receipt = receipt.clone();
        if deferred {
            dispatch = effective_deferred_receipt(&mut receipt, dispatch);
        }
        if receipt.message_parts.is_empty() && storage::bytes(&receipt)?.len() > 16 * 1024 {
            receipt = crate::delivery::durable::receipt_for(DeliveryOutcome::Unknown {
                reason: "reply_receipt_too_large".into(),
            });
            if deferred && dispatch == AnswerDispatch::NotDispatched {
                dispatch = AnswerDispatch::Indeterminate;
            }
        }
        let receipts = self
            .0
            .receipts(&attempt.operation, &record.owner, record.retained_until);
        let mut stored = receipts
            .retain(&receipt)
            .await
            .map_err(|_| ExecutionError::Unavailable)?;
        guard().await?;
        if attempt.content_hash.is_some() {
            let operations = OperationStore(self.0.clone());
            if deferred {
                let winner = operations
                    .finish_deferred(partition, record, attempt, &stored, dispatch)
                    .await?;
                if storage::bytes(&winner)? != storage::bytes(&stored)? {
                    receipt = receipts
                        .load(&winner)
                        .await
                        .map_err(|_| ExecutionError::Unavailable)?;
                    stored = winner;
                }
            } else {
                operations
                    .finish(partition, record, attempt, &stored, dispatch)
                    .await?;
            }
        }
        let mut next = record.clone();
        let confirmed_tool = matches!(kind, Kind::Tool)
            && matches!(stored.delivery, DeliveryOutcome::Confirmed { .. });
        next.confirmed_tool |= confirmed_tool;
        match kind {
            Kind::Tool => next.tool.as_mut(),
            Kind::Automatic => next.automatic.as_mut(),
        }
        .unwrap()
        .receipt = Some(stored.clone());
        match self.save_with_partition(&next, partition).await {
            Ok(version) => {
                next.version = version;
                Ok((next, receipt, stored))
            }
            Err(error @ (ExecutionError::Busy | ExecutionError::LostLease))
                if claim.is_none() || self.0.partitions.is_some() =>
            {
                // A concurrent parent close or form recovery may have already
                // committed this exact attempt and receipt bytes.
                if let Some((mut saved, version)) = self.0.read::<Record>(&next.id).await? {
                    let saved_attempt = match kind {
                        Kind::Tool => &saved.tool,
                        Kind::Automatic => &saved.automatic,
                    };
                    if (claim.is_none() || saved.closed)
                        && version > record.version
                        && saved.target == next.target
                        && saved.root == next.root
                        && saved.owner == next.owner
                        && saved.request_hash == next.request_hash
                        && saved.retained_until == next.retained_until
                        && (!confirmed_tool || saved.confirmed_tool)
                        && saved_attempt.as_ref().is_some_and(|a| {
                            a.claim == attempt.claim
                                && a.operation == attempt.operation
                                && a.content_hash == attempt.content_hash
                        })
                        && saved_attempt
                            .as_ref()
                            .and_then(|a| a.receipt.as_ref())
                            .map(storage::bytes)
                            .transpose()?
                            == Some(storage::bytes(&stored)?)
                    {
                        saved.version = version;
                        return Ok((saved, receipt, stored));
                    }
                }
                Err(error)
            }
            Err(error) => Err(error),
        }
    }
}

fn effective_deferred_receipt(
    receipt: &mut IntentReceipt,
    dispatch: AnswerDispatch,
) -> AnswerDispatch {
    if dispatch != AnswerDispatch::NotDispatched {
        return dispatch;
    }
    match &receipt.delivery {
        DeliveryOutcome::Unknown { reason }
            if receipt.message_parts.is_empty()
                && (reason == "delivery_deadline" || reason == "delayed_reply_deadline") =>
        {
            receipt.delivery = DeliveryOutcome::Rejected {
                reason: format!("{reason}_before_dispatch"),
            };
            AnswerDispatch::NotDispatched
        }
        DeliveryOutcome::Unknown { .. } => AnswerDispatch::Indeterminate,
        _ => AnswerDispatch::NotDispatched,
    }
}
