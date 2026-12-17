//! Load durable replay input once, then retain its immutable identity under the lease.
use super::*;

impl RoutedDelivery {
    /// Intent is sealed and CAS-confirmed before enqueue; its actual outcome is
    /// sealed before cursor advancement. An abandoned intent becomes Unknown.
    /// Reusing a settled receipt never sends the same frame twice.
    pub async fn deliver_frame(
        &self,
        identity: &EventIdentity,
        target_id: &str,
        lease: &mut Lease,
        frame: &RecoveryEvent,
        effect: ReplayEffect,
    ) -> Result<FrameDelivery, ExecutionError> {
        let body = self.journal.body(lease).await?;
        let context = self
            .capture_replay(identity, target_id, lease, body)
            .await?;
        self.deliver_captured(&context, lease, frame, effect).await
    }

    pub(in crate::turns::routed) async fn deliver_captured(
        &self,
        context: &crate::turns::routed::replay_context::ReplayContext,
        lease: &mut Lease,
        frame: &RecoveryEvent,
        effect: ReplayEffect,
    ) -> Result<FrameDelivery, ExecutionError> {
        context.validate(lease)?;
        self.deliver_frozen(
            context.plan(),
            context.target(),
            context.body(),
            lease,
            frame,
            effect,
        )
        .await
    }
}
