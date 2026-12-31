//! Resolve revocation operations against the original authenticated participant.

use std::sync::Arc;

use layer2_core::resource_access::execution::{
    BarrierReceiptV1, BarrierRequestV1, ExecutionError, ExecutionResult, MemberCompletionV1,
    MemberKey, ReceiverKey, ResourceReleaseGate, RuntimeExecutionControl,
};

use crate::resource_participant_route::{
    participant_control_route, ParticipantControl, ParticipantKind,
};

/// Resolve cancellation authority for the original audience, including its
/// boot. The returned identity must come from authenticated transport binding.
#[async_trait::async_trait]
pub trait ParticipantDirectory: Send + Sync {
    async fn resolve(&self, member: &MemberKey) -> ExecutionResult<Participant>;
}

pub struct Participant {
    audience: ReceiverKey,
    control: Control,
}

type Control = ParticipantControl<Arc<dyn RuntimeExecutionControl>, Arc<dyn ResourceReleaseGate>>;

impl Participant {
    // formal: no decision — Store the original authenticated audience and execution control.
    pub fn execution(audience: ReceiverKey, control: Arc<dyn RuntimeExecutionControl>) -> Self {
        Self {
            audience,
            control: Control::Execution(control),
        }
    }

    // formal: no decision — Store the original authenticated audience and release control.
    pub fn release(audience: ReceiverKey, control: Arc<dyn ResourceReleaseGate>) -> Self {
        Self {
            audience,
            control: Control::Release(control),
        }
    }

    // formal: core — Require the exact authenticated receiver and check the member kind. | resource_participant_route::participant_control_route
    pub fn require_member(&self, member: &MemberKey) -> ExecutionResult<()> {
        self.control_for(member)?;
        Ok(())
    }

    // formal: core — Keep the original control only for its recorded receiver and matching member. | resource_participant_route::participant_control_route
    fn control_for(&self, member: &MemberKey) -> ExecutionResult<&Control> {
        if !self.audience.same_receiver(member.receiver()) {
            return Err(ExecutionError::EvidenceMismatch);
        }
        let kind = match member {
            MemberKey::Execution { .. } => ParticipantKind::Execution,
            MemberKey::Release { .. } => ParticipantKind::Release,
        };
        participant_control_route(&self.control, kind).ok_or(ExecutionError::EvidenceMismatch)
    }

    // formal: core — Read the original request from the checked participant control. | resource_participant_route::participant_control_route
    pub async fn receipt(&self, request: &BarrierRequestV1) -> ExecutionResult<Option<MemberCompletionV1>> {
        match self.control_for(&request.member)? {
            Control::Execution(control) => Ok(control
                .stop_receipt(request)
                .await?
                .map(|receipt| MemberCompletionV1::Execution { receipt })),
            Control::Release(control) => Ok(control
                .receipt(request)
                .await?
                .map(|receipt| MemberCompletionV1::Release { receipt })),
        }
    }

    // formal: core — Install the original request on the checked participant control. | resource_participant_route::participant_control_route
    pub async fn barrier(&self, request: &BarrierRequestV1) -> ExecutionResult<BarrierReceiptV1> {
        match self.control_for(&request.member)? {
            Control::Execution(control) => Ok(control.install_barrier(request).await?),
            Control::Release(control) => control.install_barrier(request).await,
        }
    }

    // formal: core — Stop the original request on the checked participant control. | resource_participant_route::participant_control_route
    pub async fn stop(&self, request: &BarrierRequestV1) -> ExecutionResult<MemberCompletionV1> {
        match self.control_for(&request.member)? {
            Control::Execution(control) => Ok(MemberCompletionV1::Execution {
                receipt: control.cancel(request).await?,
            }),
            Control::Release(control) => Ok(MemberCompletionV1::Release {
                receipt: control.close(request).await?,
            }),
        }
    }
}
