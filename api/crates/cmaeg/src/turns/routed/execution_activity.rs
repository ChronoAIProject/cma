use super::{ExecutionError, FrozenTurn, Journal, Lease};
use crate::{
    ingress::routing_store::{AdmittedPlan, EventIdentity, StoredTarget},
    providers::{RecoveryEvent, ResponsesEvent},
    turns::execution_receipt::{verified_change, ExecutionScope, ExecutionVerifiers},
};
use std::{sync::Arc, time::Duration};

impl Journal {
    pub(crate) fn with_execution_verifiers(mut self, verifiers: Arc<ExecutionVerifiers>) -> Self {
        self.execution_verifiers = verifiers;
        self
    }

    /// Retain only bounded verified evidence, before acknowledging the frame.
    /// Delivery has already settled. Failure here cannot authorize a resend.
    pub(super) async fn acknowledge_frame(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        frame: &RecoveryEvent,
        body: &FrozenTurn,
    ) -> Result<(), ExecutionError> {
        self.retain_execution(plan, target, lease, frame, body)
            .await?;
        self.acknowledge_delivery(lease, &frame.response_id, frame.sequence_number)
            .await?;
        let _ = self
            .project_execution(&plan.identity, target.launch.consumer.as_str(), lease)
            .await;
        Ok(())
    }

    async fn retain_execution(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        frame: &RecoveryEvent,
        body: &FrozenTurn,
    ) -> Result<(), ExecutionError> {
        if self.activity.is_none() || !matches!(frame.event, ResponsesEvent::Completed { .. }) {
            return Ok(());
        }
        let checkpoint = lease
            .state
            .delivery
            .as_ref()
            .ok_or(ExecutionError::Corrupt)?;
        if checkpoint.execution_attribution.is_some() {
            return Ok(());
        }
        if !checkpoint.terminal
            || !checkpoint.status.settled()
            || checkpoint.cursor != frame.sequence_number
            || checkpoint.response_id != frame.response_id
        {
            return Err(ExecutionError::Corrupt);
        }
        let Some(attribution) = self.frame_execution_attribution(plan, target, frame, body) else {
            return Ok(());
        };
        let mut next = lease.state.clone();
        next.delivery
            .as_mut()
            .ok_or(ExecutionError::Corrupt)?
            .execution_attribution = Some(attribution);
        self.commit(lease, next).await
    }

    pub(super) fn frame_execution_attribution(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        frame: &RecoveryEvent,
        body: &FrozenTurn,
    ) -> Option<crate::activity::ExecutionAttribution> {
        if self.activity.is_none() || !matches!(frame.event, ResponsesEvent::Completed { .. }) {
            return None;
        }
        let provider = target.launch.provider.slug.as_str();
        let verifier = self.execution_verifiers.verifier(provider)?;
        let scope = ExecutionScope {
            provider: provider.into(),
            channel_record_id: plan.identity.record_id.to_string(),
            event_id: plan.identity.event_id.to_string(),
            consumer_id: target.launch.consumer.to_string(),
            response_id: frame.response_id.clone(),
            command_id: body
                .execution_binding
                .as_ref()
                .map(|binding| binding.command_id.clone()),
        };
        verified_change(verifier, &scope, &frame.event)
            .and_then(|change| change.execution_attribution)
    }

    /// Retry Activity independently once the delivery cursor is acknowledged.
    /// An unavailable projection never returns the terminal frame to delivery.
    pub(super) async fn project_execution(
        &self,
        identity: &EventIdentity,
        consumer: &str,
        lease: &Lease,
    ) -> Result<(), ExecutionError> {
        self.project_execution_state(identity, consumer, &lease.state)
            .await
    }

    pub(super) async fn project_execution_state(
        &self,
        identity: &EventIdentity,
        consumer: &str,
        state: &super::TargetState,
    ) -> Result<(), ExecutionError> {
        let Some(activity) = &self.activity else {
            return Ok(());
        };
        let (super::Phase::Accepted {
            response_id,
            durable_cursor,
        }
        | super::Phase::Completed {
            response_id,
            durable_cursor,
        }) = &state.phase
        else {
            return Err(ExecutionError::Corrupt);
        };
        let attribution = state
            .delivery
            .as_ref()
            .and_then(|checkpoint| checkpoint.execution_attribution.clone());
        let mut change = if let Some(attribution) = attribution {
            let checkpoint = state.delivery.as_ref().ok_or(ExecutionError::Corrupt)?;
            if response_id != &checkpoint.response_id || *durable_cursor != Some(checkpoint.cursor)
            {
                return Err(ExecutionError::Corrupt);
            }
            crate::activity::Change::execution_attribution(consumer, attribution)
        } else {
            let mut change = crate::activity::Change::state(
                consumer,
                crate::activity::ConsumerState::Accepted,
                Some(response_id.clone()),
            );
            change.state = None;
            change
        };
        if state.projection.is_some() {
            change.agent_id = self
                .load_retained_projection(state)
                .await?
                .and_then(|projection| projection.native_agent_id);
        }
        if change.agent_id.is_none() && change.execution_attribution.is_none() {
            return Ok(());
        }
        tokio::time::timeout(
            Duration::from_secs(3),
            activity.change(
                identity.record_id.as_str(),
                identity.event_id.as_str(),
                &change,
            ),
        )
        .await
        .map_err(|_| ExecutionError::Unavailable)?
        .map_err(|_| ExecutionError::Unavailable)
    }
}
