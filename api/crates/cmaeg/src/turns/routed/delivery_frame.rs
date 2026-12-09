//! Common authenticated frame shape and lifecycle observations.
use super::*;

impl RoutedDelivery {
    pub(super) fn frame_checkpoint(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        body: &super::super::FrozenTurn,
        lease: &Lease,
        frame: &RecoveryEvent,
        effect: &ReplayEffect,
    ) -> Result<
        (
            DeliveryCheckpoint,
            Option<crate::delivery::local_stream::CustomStreamEffect>,
        ),
        ExecutionError,
    > {
        let Phase::Accepted { response_id, .. } = &lease.state.phase else {
            return Err(ExecutionError::Invalid);
        };
        if response_id != &frame.response_id
            || frame.raw["sequence_number"].as_u64() != Some(frame.sequence_number)
            || frame
                .raw
                .get("response_id")
                .is_some_and(|id| id.as_str() != Some(response_id.as_str()))
        {
            return Err(ExecutionError::Invalid);
        }
        // The SSE decoder bounds raw frames. Persist only their digest, using
        // the same encoding as ReplayProjection, so every accepted frame can
        // be acknowledged even when its snapshot exceeds the effect budget.
        let trace_contract = frame.trace_contract
            || lease.state.delivery.as_ref().is_some_and(|previous| {
                previous.cursor == frame.sequence_number && previous.trace_contract
            });
        let frame_hash = super::super::replay_frame::hash(frame, trace_contract)?;
        if !super::super::replay_frame::shape_matches(frame) {
            return Err(ExecutionError::Invalid);
        }
        let effect_hash = super::super::replay_frame::bounded_effect_hash(effect)?;
        let custom_effect = effect_for(body, frame, effect)?;
        if custom_effect.is_some() && !self.coordinator.supports_custom_stream() {
            return Err(ExecutionError::Unsupported);
        }
        let checkpoint = DeliveryCheckpoint {
            trace_contract,
            response_id: response_id.clone(),
            cursor: frame.sequence_number,
            frame_hash,
            effect_hash,
            status: DeliveryStatus::Intent,
            execution_attribution: None,
            custom: custom_effect.as_ref().map(|effect| {
                CustomCheckpoint::new(
                    &super::super::model::delivery_event(plan, target),
                    &body.delivery.policy.sinks,
                    super::super::custom_delivery::sends_webhook(plan, effect),
                )
            }),
            terminal: matches!(
                frame.event,
                ResponsesEvent::Completed { .. }
                    | ResponsesEvent::Failed { .. }
                    | ResponsesEvent::Incomplete { .. }
            ),
        };
        Ok((checkpoint, custom_effect))
    }

    pub(super) async fn observe_new_frame(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        frame: &RecoveryEvent,
        effect: &ReplayEffect,
    ) {
        // Only a new, validated frame can establish an exact observation time.
        let produced = matches!(frame.event, ResponsesEvent::OutputTextDone { .. })
            || (matches!(frame.event, ResponsesEvent::Completed { .. })
                && matches!(
                    effect,
                    ReplayEffect::Reply(_)
                        | ReplayEffect::Custom(
                            crate::delivery::local_stream::CustomStreamEffect::Completed {
                                final_text: Some(_)
                            }
                        )
                ));
        if produced {
            self.journal
                .observe(
                    &plan.identity,
                    crate::activity::Change::state(
                        target.launch.consumer.as_str(),
                        crate::activity::ConsumerState::Produced,
                        Some(frame.response_id.clone()),
                    ),
                )
                .await;
        }
        let terminal_state = match frame.event {
            ResponsesEvent::Completed { .. } => Some(crate::activity::ConsumerState::Completed),
            ResponsesEvent::Failed { .. } | ResponsesEvent::Incomplete { .. } => {
                Some(crate::activity::ConsumerState::Failed)
            }
            _ => None,
        };
        if let Some(state) = terminal_state {
            self.journal
                .observe(
                    &plan.identity,
                    crate::activity::Change::state(
                        target.launch.consumer.as_str(),
                        state,
                        Some(frame.response_id.clone()),
                    ),
                )
                .await;
        }
    }
}
