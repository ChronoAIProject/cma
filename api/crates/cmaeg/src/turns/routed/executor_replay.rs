//! Replay preserves the exact frame order and publishes ready effect-free prefixes atomically.
use super::batch::BatchWindow;
use super::*;
use crate::turns::routed::{
    self as routed,
    replay_batch::{ReadyFrames, ReplayFrames},
};

impl RoutedTargetExecutor {
    pub(super) async fn replay(
        &self,
        work: &WorkItem,
        dispatcher: &routed::Dispatcher,
        lease: &mut Lease,
        context: &routed::replay_context::ReplayContext,
        released: &mut bool,
        association: &mut Option<PendingAssociation>,
    ) -> Result<Disposition, ExecutionError> {
        let journal = dispatcher.journal();
        let routed::Phase::Accepted {
            response_id,
            durable_cursor,
        } = lease.state.phase.clone()
        else {
            return Err(ExecutionError::Invalid);
        };
        let body = context.body();
        if journal.renewal_due(lease) {
            journal.renew(lease).await?;
        }
        let mut acknowledge_at = progress_due(journal, lease, body);
        let mut projection = if lease.state.projection.is_none() && durable_cursor.is_none() {
            ReplayProjection::new(response_id.clone())
        } else {
            match tokio::time::timeout(GET_BOUND, journal.load_projection(lease)).await {
                Ok(Ok(Some(projection))) => projection,
                Ok(Ok(None)) if durable_cursor.is_none() => {
                    ReplayProjection::new(response_id.clone())
                }
                Ok(Ok(None)) => return Err(ExecutionError::Corrupt),
                Ok(Err(error)) => return Err(error),
                Err(_) => return Ok(Disposition::Retry(RETRY)),
            }
        };
        if projection.terminal_acknowledged(lease) {
            routed_turn::replayed();
            journal
                .project_execution(&work.identity, body.delivery.consumer.as_str(), lease)
                .await?;
            *released = journal.complete_for_executor(lease, &response_id).await?;
            journal
                .observe(
                    &work.identity,
                    crate::activity::Change::settled(
                        body.delivery.consumer.as_str(),
                        response_id.clone(),
                    ),
                )
                .await;
            return Ok(Disposition::Settled);
        }
        if lease.state.delivery.as_ref().is_some_and(|v| {
            matches!(
                v.status,
                routed::DeliveryStatus::Unknown | routed::DeliveryStatus::Partial { .. }
            )
        }) {
            return Ok(Disposition::Settled);
        }
        let inspect_primary = journal.accepted_answer_receipts
            && body.delivery.auto_final
            && body.delivery.destination == cmaeg_core::channel::ReplyChoice::Origin
            && !routed::custom_delivery::is_custom_origin(body);
        if !inspect_primary
            && matches!(
                routed::tool_reply_store::ReplyStore(journal.clone(), lease.partition.clone())
                    .status(context.plan(), context.target())
                    .await?,
                ToolReplyStatus::Unknown
            )
            && self
                .delivery
                .captured_tool_reply_status(context, lease)
                .await?
                == ToolReplyStatus::Unknown
        {
            return Ok(Disposition::Settled);
        }
        let started = Instant::now();
        let mut observed = 0;
        let mut trace = BoundOperation::start(projection.trace.get(), Stage::Replay);
        for _ in 0..MAX_RECONNECTS {
            if started.elapsed() >= self.invocation_bound {
                break;
            }
            if journal.renewal_due(lease) {
                journal.renew(lease).await?;
            }
            let mut attached = match tokio::time::timeout(
                GET_BOUND,
                self.port
                    .reattach_captured(context, lease, projection.native_agent_id.as_deref()),
            )
            .await
            {
                Ok(Ok(attached)) => {
                    routed_turn::reconnected();
                    attached
                }
                Ok(Err(ReattachError::Execution(error))) => {
                    if error == ExecutionError::AuthorityChanged {
                        routed_turn::stage_failure("stream_authority_changed");
                    }
                    return Err(error);
                }
                Ok(Err(ReattachError::Provider(_))) | Err(_) => {
                    routed_turn::stream_failure();
                    continue;
                }
            };
            if journal.renewal_due(lease) {
                journal.renew(lease).await?;
            }
            let mut renew_at = Instant::now() + self.renew_interval;
            // Retain the canonical association with the existing projection
            // writes only. A later snapshot or attempt cannot replace it.
            if let Some(association) = attached.snapshot.trace {
                projection.trace.bind(association);
            }
            if trace.is_none() {
                trace = BoundOperation::start(projection.trace.get(), Stage::Replay);
            }
            *association = if projection.native_agent_id.is_none() {
                projection.native_agent_id = Some(attached.snapshot.native_agent_id);
                Some(PendingAssociation {
                    projection: projection.clone(),
                    previous: lease.state.projection.clone(),
                })
            } else {
                None
            };
            if association.is_some() {
                observe_association(journal, work, body, &projection).await;
            }
            let mut frames = ReplayFrames::new(&mut attached.stream.events);
            let prefetched = frames.ready();
            if let Some(frame) = prefetched {
                frames.retain(frame);
            } else {
                persist_association(association, journal, lease).await?;
            }
            let result: Result<Option<Disposition>, ExecutionError> = async {
                loop {
                    let now = Instant::now();
                    if now.duration_since(started) >= self.invocation_bound
                        || observed >= self.frame_limit
                    {
                        return Ok(Some(Disposition::Retry(RETRY)));
                    }
                    // A busy stream must not postpone the heartbeat. Keep the exact
                    // lease guard on every frame and renew on the configured cadence.
                    if now >= renew_at {
                        journal.renew(lease).await?;
                        renew_at = Instant::now() + self.renew_interval;
                    }
                    if acknowledge_at.is_some_and(|due| now >= due) {
                        acknowledge_at = None;
                        dispatcher
                            .acknowledge_progress(&work.identity, &work.target_id, lease)
                            .await?;
                    }
                    let wake_at = acknowledge_at.map_or(renew_at, |due| due.min(renew_at));
                    let frame = match tokio::time::timeout_at(wake_at, frames.recv()).await {
                        Ok(Some(Ok(frame))) => frame,
                        Ok(Some(Err(_))) | Ok(None) => {
                            routed_turn::stream_failure();
                            break;
                        }
                        Err(_) => continue,
                    };
                    let ready = self
                        .collect_ready_frames(
                            context,
                            lease,
                            &projection,
                            frame,
                            &mut frames,
                            BatchWindow {
                                remaining: self.frame_limit - observed,
                                until: wake_at
                                    .min(started + self.invocation_bound)
                                    .min(journal.execution_deadline(lease)?),
                            },
                        )
                        .await?;
                    observed += match &ready {
                        ReadyFrames::One(_) => 1,
                        ReadyFrames::Batch(batch) => batch.count(),
                    };
                    let mut completed = false;
                    let delivered = match ready {
                        ReadyFrames::Batch(batch) => {
                            routed_turn::terminal(&batch.last().event);
                            if trace.is_none() {
                                trace = BoundOperation::start(
                                    batch.projection().trace.get(),
                                    Stage::Replay,
                                );
                            }
                            let delivery = self
                                .delivery
                                .settle_no_effect_batch_for_executor(context, lease, &batch);
                            let result = match &trace {
                                Some(trace) => trace.within(delivery).await,
                                None => delivery.await,
                            };
                            *released |=
                                matches!(lease.state.phase, routed::Phase::Completed { .. });
                            projection = batch.into_projection();
                            result.map(|(delivery, released)| {
                                completed = released;
                                delivery
                            })
                        }
                        ReadyFrames::One(mut frame) => {
                            // Preserve the persisted diagnostic hash mode across a flag
                            // rollback, without regenerating IDs or requiring new headers.
                            projection.retain_trace_contract(&mut frame);
                            let primary = routed::AcceptedAnswerIdentity::from_frame(
                                &frame,
                                journal.accepted_answer_receipts,
                            )?
                            .is_some()
                                && inspect_primary;
                            let pending = projection.pending_effect(&frame)?;
                            let fresh = pending.is_none();
                            let effect = if let Some(effect) = pending {
                                effect
                            } else {
                                // The shared answer operation handles both matching and
                                // unrelated guards for a committed primary frame.
                                let durable_reply = if !primary
                                    && projection.needs_tool_receipt(&frame, body)
                                {
                                    match self
                                        .delivery
                                        .captured_tool_reply_status(context, lease)
                                        .await?
                                    {
                                        ToolReplyStatus::None => false,
                                        ToolReplyStatus::Confirmed => true,
                                        ToolReplyStatus::Pending
                                            if journal.partitions.is_some() =>
                                        {
                                            match self.wait_for_tool(work, journal, lease).await? {
                                                ToolReplyStatus::Confirmed => true,
                                                ToolReplyStatus::Unknown => {
                                                    return Ok(Some(Disposition::Settled))
                                                }
                                                ToolReplyStatus::Pending => {
                                                    return Ok(Some(Disposition::Retry(RETRY)))
                                                }
                                                ToolReplyStatus::None => false,
                                            }
                                        }
                                        ToolReplyStatus::Pending => {
                                            return Ok(Some(Disposition::Retry(RETRY)))
                                        }
                                        ToolReplyStatus::Unknown => {
                                            return Ok(Some(Disposition::Settled))
                                        }
                                    }
                                } else {
                                    false
                                };
                                let tool_replied = durable_reply
                                    || self.tracker.has_tool_reply(
                                        body.event_context.event_ref.as_str(),
                                        (journal.clock)(),
                                    );
                                projection.project(
                                    &frame,
                                    body,
                                    tool_replied,
                                    &self.failure_text,
                                )?
                            };
                            routed_turn::terminal(&frame.event);
                            if trace.is_none() {
                                trace =
                                    BoundOperation::start(projection.trace.get(), Stage::Replay);
                            }
                            let delivery = async {
                                if fresh && matches!(effect, routed::ReplayEffect::NoEffect) {
                                    if let Some(result) = self
                                        .delivery
                                        .settle_no_effect(context, lease, &frame, &projection)
                                        .await?
                                    {
                                        return Ok(result);
                                    }
                                }
                                if fresh {
                                    journal.save_projection(lease, &projection).await?;
                                }
                                Box::pin(self.deliver_with_tool_wait(
                                    context, journal, lease, &frame, effect, primary,
                                ))
                                .await
                            };
                            match &trace {
                                Some(trace) => trace.within(delivery).await,
                                None => delivery.await,
                            }
                        }
                    }
                    .map_err(|error| {
                        if error == ExecutionError::AuthorityChanged {
                            routed_turn::stage_failure("stream_authority_changed");
                        }
                        error
                    })?;
                    persist_association(association, journal, lease).await?;
                    match delivered {
                        FrameDelivery::Unknown => return Ok(Some(Disposition::Settled)),
                        FrameDelivery::Settled { .. } => {}
                    }
                    if completed || projection.terminal_acknowledged(lease) {
                        routed_turn::acknowledge_terminal();
                        if completed {
                            *released = true;
                        } else {
                            journal
                                .project_execution(
                                    &work.identity,
                                    body.delivery.consumer.as_str(),
                                    lease,
                                )
                                .await?;
                            *released = journal.complete_for_executor(lease, &response_id).await?;
                        }
                        journal
                            .observe(
                                &work.identity,
                                crate::activity::Change::settled(
                                    body.delivery.consumer.as_str(),
                                    response_id.clone(),
                                ),
                            )
                            .await;
                        if let Some(trace) = trace.take() {
                            trace.finish(Outcome::Completed);
                        }
                        return Ok(Some(Disposition::Settled));
                    }
                }
                Ok(None)
            }
            .await;
            persist_association(association, journal, lease).await?;
            if let Some(disposition) = result? {
                return Ok(disposition);
            }
            // EOF, malformed/truncated replay, or observation errors retain the
            // accepted response and committed cursor. Reconnect uses GET only.
        }
        routed_turn::exhausted();
        Ok(Disposition::Retry(RETRY))
    }
}

pub(super) struct PendingAssociation {
    projection: ReplayProjection,
    previous: Option<routed::projection_store::ProjectionReference>,
}

pub(super) async fn persist_association(
    pending: &mut Option<PendingAssociation>,
    journal: &Journal,
    lease: &mut Lease,
) -> Result<(), ExecutionError> {
    let Some(association) = pending.as_ref() else {
        return Ok(());
    };
    if lease.state.projection == association.previous {
        // A frame failed or replay stopped before publication. Retain only the
        // association, without publishing any uncommitted frame projection.
        journal
            .save_projection(lease, &association.projection)
            .await?;
    }
    *pending = None;
    Ok(())
}

async fn observe_association(
    journal: &Journal,
    work: &WorkItem,
    body: &FrozenTurn,
    projection: &ReplayProjection,
) {
    let mut change = crate::activity::Change::state(
        body.delivery.consumer.as_str(),
        crate::activity::ConsumerState::Accepted,
        Some(projection.response_id.clone()),
    );
    change.agent_id = projection.native_agent_id.clone();
    journal.observe(&work.identity, change).await;
}

#[cfg(test)]
#[path = "executor_projection_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "association_recovery_tests.rs"]
mod association_recovery_tests;
