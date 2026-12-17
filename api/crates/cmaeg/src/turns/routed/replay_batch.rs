//! A bounded, validated prefix without external effects; the original lease owns publication.
use super::{
    replay_projection::ReplayProjection, ExecutionError, FrozenTurn, Lease, Phase, ReplayEffect,
    TargetState,
};
use crate::providers::{ProviderError, RecoveryEvent, ResponsesEvent};
use tokio::sync::mpsc;

pub(super) const MAX_FRAMES: usize = 16;
pub(super) const MAX_BYTES: usize = 64 * 1024;

pub(super) struct ReplayFrames<'a> {
    receiver: &'a mut mpsc::Receiver<Result<RecoveryEvent, ProviderError>>,
    pending: Option<Result<RecoveryEvent, ProviderError>>,
}
impl<'a> ReplayFrames<'a> {
    pub fn new(receiver: &'a mut mpsc::Receiver<Result<RecoveryEvent, ProviderError>>) -> Self {
        Self {
            receiver,
            pending: None,
        }
    }
    pub async fn recv(&mut self) -> Option<Result<RecoveryEvent, ProviderError>> {
        match self.pending.take() {
            Some(frame) => Some(frame),
            None => self.receiver.recv().await,
        }
    }
    pub fn ready(&mut self) -> Option<Result<RecoveryEvent, ProviderError>> {
        self.pending
            .take()
            .or_else(|| self.receiver.try_recv().ok())
    }
    pub fn retain(&mut self, frame: Result<RecoveryEvent, ProviderError>) {
        assert!(self.pending.is_none());
        self.pending = Some(frame);
    }
}

pub(super) struct NoEffectBatch {
    base: TargetState,
    projection: ReplayProjection,
    last: Option<RecoveryEvent>,
    count: usize,
    bytes: usize,
}
impl NoEffectBatch {
    pub fn new(
        lease: &Lease,
        projection: &ReplayProjection,
    ) -> Result<Option<Self>, ExecutionError> {
        projection.validate(lease)?;
        let Phase::Accepted { durable_cursor, .. } = &lease.state.phase else {
            return Err(ExecutionError::Invalid);
        };
        if lease.state.delivery.as_ref().is_some_and(|checkpoint| {
            !checkpoint.status.settled()
                || checkpoint.terminal
                || Some(checkpoint.cursor) != *durable_cursor
        }) {
            return Ok(None);
        }
        Ok(Some(Self {
            base: lease.state.clone(),
            projection: projection.clone(),
            last: None,
            count: 0,
            bytes: 0,
        }))
    }
    pub fn count(&self) -> usize {
        self.count
    }
    pub fn projection(&self) -> &ReplayProjection {
        &self.projection
    }
    pub fn into_projection(self) -> ReplayProjection {
        self.projection
    }
    pub fn last(&self) -> &RecoveryEvent {
        self.last.as_ref().expect("nonempty batch")
    }
    pub fn validate_base(&self, lease: &Lease) -> Result<(), ExecutionError> {
        if self.count == 0 || self.base != lease.state {
            return Err(ExecutionError::LostLease);
        }
        Ok(())
    }
    pub fn needs_tool_receipt(&self, frame: &RecoveryEvent, body: &FrozenTurn) -> bool {
        self.projection.needs_tool_receipt(frame, body)
    }
    pub fn eligible(&self, frame: &RecoveryEvent, body: &FrozenTurn) -> bool {
        !super::custom_delivery::is_custom_origin(body)
            && matches!(
                frame.event,
                ResponsesEvent::Created { .. }
                    | ResponsesEvent::InProgress { .. }
                    | ResponsesEvent::OutputTextDelta { .. }
                    | ResponsesEvent::Completed { .. }
            )
    }
    /// Returning the frame preserves an unconsumed boundary for the ordinary path.
    pub fn push(
        &mut self,
        mut frame: RecoveryEvent,
        body: &FrozenTurn,
        tool_replied: bool,
        accepted_answers: bool,
        failure_text: &str,
    ) -> Result<Option<RecoveryEvent>, ExecutionError> {
        if !self.eligible(&frame, body) || self.count == MAX_FRAMES {
            return Ok(Some(frame));
        }
        let bytes = serde_json::to_vec(&frame.raw)
            .map_err(|_| ExecutionError::Invalid)?
            .len();
        if bytes > MAX_BYTES.saturating_sub(self.bytes) {
            return Ok(Some(frame));
        }
        self.projection.retain_trace_contract(&mut frame);
        if self.projection.pending_effect(&frame)?.is_some()
            || super::AcceptedAnswerIdentity::from_frame(&frame, accepted_answers)?.is_some()
        {
            return Ok(Some(frame));
        }
        let Phase::Accepted {
            response_id,
            durable_cursor,
        } = &self.base.phase
        else {
            unreachable!()
        };
        let first = durable_cursor.map_or(Some(0), |cursor| cursor.checked_add(1));
        if frame.response_id != *response_id
            || first.and_then(|first| first.checked_add(self.count as u64))
                != Some(frame.sequence_number)
            || frame.raw["sequence_number"].as_u64() != Some(frame.sequence_number)
            || frame
                .raw
                .get("response_id")
                .is_some_and(|id| id.as_str() != Some(response_id.as_str()))
            || !super::replay_frame::shape_matches(&frame)
        {
            return Err(ExecutionError::Invalid);
        }
        let mut projection = self.projection.clone();
        if !matches!(
            projection.project(&frame, body, tool_replied, failure_text)?,
            ReplayEffect::NoEffect
        ) {
            return Ok(Some(frame));
        }
        self.projection = projection;
        self.last = Some(frame);
        self.count += 1;
        self.bytes += bytes;
        Ok(None)
    }
}

pub(super) enum ReadyFrames {
    One(Box<RecoveryEvent>),
    Batch(Box<NoEffectBatch>),
}

#[cfg(test)]
#[path = "replay_batch_tests.rs"]
mod tests;
