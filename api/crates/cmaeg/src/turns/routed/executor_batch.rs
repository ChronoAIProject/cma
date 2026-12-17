use super::*;
use crate::turns::routed::{
    replay_batch::{NoEffectBatch, ReadyFrames, ReplayFrames},
    replay_context::ReplayContext,
};

pub(super) struct BatchWindow {
    pub remaining: usize,
    pub until: Instant,
}

impl RoutedTargetExecutor {
    pub(super) async fn collect_ready_frames(
        &self,
        context: &ReplayContext,
        lease: &Lease,
        projection: &ReplayProjection,
        first: crate::providers::RecoveryEvent,
        frames: &mut ReplayFrames<'_>,
        window: BatchWindow,
    ) -> Result<ReadyFrames, ExecutionError> {
        let dispatcher = self.port.clone().dispatcher();
        let journal = dispatcher.journal();
        let Some(mut batch) = NoEffectBatch::new(lease, projection)? else {
            return Ok(ReadyFrames::One(Box::new(first)));
        };
        let mut next = first;
        loop {
            if batch.count() >= window.remaining
                || Instant::now() >= window.until
                || !batch.eligible(&next, context.body())
            {
                if batch.count() == 0 {
                    return Ok(ReadyFrames::One(Box::new(next)));
                }
                frames.retain(Ok(next));
                break;
            }
            let tool_replied = if batch.needs_tool_receipt(&next, context.body()) {
                match crate::turns::routed::tool_reply_store::ReplyStore(
                    journal.clone(),
                    lease.partition.clone(),
                )
                .status(context.plan(), context.target())
                .await?
                {
                    ToolReplyStatus::None => false,
                    ToolReplyStatus::Confirmed => true,
                    ToolReplyStatus::Pending | ToolReplyStatus::Unknown => {
                        if batch.count() == 0 {
                            return Ok(ReadyFrames::One(Box::new(next)));
                        }
                        frames.retain(Ok(next));
                        break;
                    }
                }
            } else {
                false
            } || self.tracker.has_tool_reply(
                context.body().event_context.event_ref.as_str(),
                (journal.clock)(),
            );
            if Instant::now() >= window.until {
                if batch.count() == 0 {
                    return Ok(ReadyFrames::One(Box::new(next)));
                }
                frames.retain(Ok(next));
                break;
            }
            if let Some(boundary) = batch.push(
                next,
                context.body(),
                tool_replied,
                journal.accepted_answer_receipts,
                &self.failure_text,
            )? {
                if batch.count() == 0 {
                    return Ok(ReadyFrames::One(Box::new(boundary)));
                }
                frames.retain(Ok(boundary));
                break;
            }
            if batch
                .projection()
                .last
                .as_ref()
                .is_some_and(|last| last.terminal)
                || batch.count()
                    >= window
                        .remaining
                        .min(crate::turns::routed::replay_batch::MAX_FRAMES)
            {
                break;
            }
            match frames.ready() {
                Some(Ok(frame)) => next = frame,
                Some(Err(error)) => {
                    frames.retain(Err(error));
                    break;
                }
                None => break,
            }
        }
        Ok(ReadyFrames::Batch(Box::new(batch)))
    }
}

#[cfg(test)]
#[path = "executor_batch_tests.rs"]
mod tests;
