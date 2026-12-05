//! An immutable replay input, bound to the exact frozen body in the owned target.
use super::{
    dispatcher::{admission_error, current_target},
    model::BodyReference,
    storage,
    tool_reply_store::ReplyStore,
    ExecutionError, FrozenTurn, Lease, RoutedDelivery, ToolReplyStatus,
};
use crate::ingress::routing_store::{AdmittedPlan, EventIdentity, StoredTarget};
use std::sync::Arc;

/// An opaque snapshot of the original admission selected by the dispatcher.
/// Its contents and constructor are private; it grants no current execution authority.
pub struct ReplayPlan {
    plan: Arc<AdmittedPlan>,
    target: usize,
    version: u64,
}
impl ReplayPlan {
    pub(super) fn captured(plan: Arc<AdmittedPlan>, target: usize, lease: &Lease) -> Self {
        Self {
            plan,
            target,
            version: lease.state.version,
        }
    }
}

pub(super) struct ReplayContext {
    plan: Arc<AdmittedPlan>,
    target: usize,
    body: FrozenTurn,
    reference: BodyReference,
}
impl ReplayContext {
    pub fn plan(&self) -> &AdmittedPlan {
        &self.plan
    }
    pub fn target(&self) -> &StoredTarget {
        &self.plan.targets[self.target]
    }
    pub fn body(&self) -> &FrozenTurn {
        &self.body
    }

    pub fn validate(&self, lease: &Lease) -> Result<(), ExecutionError> {
        let target = self
            .plan
            .targets
            .get(self.target)
            .ok_or(ExecutionError::Invalid)?;
        let state = &lease.state;
        if state.id != target.id
            || state.root != self.plan.admission_id
            || state.owner != self.plan.identity.owner
            || state.request_hash != self.plan.request_hash
            || state.retained_until != self.plan.retained_until
            || state.event_expires_at != target.launch.event.expires_at
            || state.body.as_ref() != Some(&self.reference)
        {
            return Err(ExecutionError::Invalid);
        }
        Ok(())
    }
}

impl RoutedDelivery {
    pub(super) async fn capture_replay(
        &self,
        identity: &EventIdentity,
        target_id: &str,
        lease: &Lease,
        body: FrozenTurn,
    ) -> Result<ReplayContext, ExecutionError> {
        self.journal.guard(lease).await?;
        let plan = self
            .plans
            .load(identity)
            .await
            .map_err(admission_error)?
            .ok_or(ExecutionError::Invalid)?;
        let target = plan
            .targets
            .iter()
            .position(|target| target.id == target_id)
            .ok_or(ExecutionError::Invalid)?;
        self.capture_replay_plan(
            ReplayPlan::captured(plan.into(), target, lease),
            lease,
            body,
        )
        .await
    }

    pub(super) async fn capture_replay_plan(
        &self,
        proof: ReplayPlan,
        lease: &Lease,
        body: FrozenTurn,
    ) -> Result<ReplayContext, ExecutionError> {
        if proof.version != lease.state.version {
            return Err(ExecutionError::LostLease);
        }
        let ReplayPlan { plan, target, .. } = proof;
        let reference = lease.state.body.clone().ok_or(ExecutionError::Corrupt)?;
        let encoded = storage::bytes(&body)?;
        if encoded.len() != reference.len || storage::hash(&encoded) != reference.hash {
            return Err(ExecutionError::Corrupt);
        }
        let context = ReplayContext {
            plan,
            target,
            body,
            reference,
        };
        context.validate(lease)?;
        self.journal.guard(lease).await?;
        Ok(context)
    }

    pub(super) async fn captured_tool_reply_status(
        &self,
        context: &ReplayContext,
        lease: &Lease,
    ) -> Result<ToolReplyStatus, ExecutionError> {
        context.validate(lease)?;
        self.journal.guard(lease).await?;
        context.body().validate_settlement(
            context.plan(),
            context.target(),
            &self.journal.keys,
            (self.journal.clock)(),
        )?;
        current_target(self.authority.as_ref(), context.plan(), context.target()).await?;
        let status = ReplyStore(self.journal.clone(), lease.partition.clone())
            .status(context.plan(), context.target())
            .await?;
        self.journal.guard(lease).await?;
        Ok(status)
    }
}

#[cfg(test)]
#[path = "replay_context_tests.rs"]
mod tests;
