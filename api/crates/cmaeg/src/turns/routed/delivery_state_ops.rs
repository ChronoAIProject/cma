use super::*;

impl RoutedDelivery {
    pub(in crate::turns::routed) async fn close(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &Lease,
    ) -> Result<bool, ExecutionError> {
        match ReplyStore(self.journal.clone(), lease.partition.clone())
            .close(plan, target)
            .await?
        {
            ToolReplyStatus::Pending => Err(ExecutionError::Busy),
            ToolReplyStatus::Unknown => Ok(false),
            ToolReplyStatus::None | ToolReplyStatus::Confirmed => Ok(true),
        }
    }

    pub(in crate::turns::routed) async fn record(
        &self,
        lease: &mut Lease,
        status: DeliveryStatus,
    ) -> Result<(), ExecutionError> {
        self.journal.guard(lease).await?;
        let mut next = lease.state.clone();
        next.delivery
            .as_mut()
            .ok_or(ExecutionError::Corrupt)?
            .status = status;
        self.journal.commit(lease, next).await
    }
}
