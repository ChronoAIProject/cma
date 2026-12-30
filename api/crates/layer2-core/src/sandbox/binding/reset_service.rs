use super::{BindingError, ConversationResetReceipt, ConversationResetRequest};

impl super::BindingService {
    pub async fn conversation_reset_receipt(
        &self,
        caller: &crate::Caller,
        mut request: ConversationResetRequest,
    ) -> Result<Option<ConversationResetReceipt>, BindingError> {
        request.manager = caller.subject.clone();
        request.validate()?;
        let binding = self
            .read_for_retirement(caller, &request.binding_id)
            .await?;
        let scope = if request.idempotency_binding_id == request.binding_id {
            binding.clone()
        } else {
            self.read_for_retirement(caller, &request.idempotency_binding_id)
                .await?
        };
        request.authorize(&binding, &scope)?;
        self.store
            .conversation_reset_state(&request.idempotency_binding_id)
            .await?
            .replay(&request)
    }

    pub async fn reset_conversation(
        &self,
        caller: &crate::Caller,
        mut request: ConversationResetRequest,
        enabled: bool,
    ) -> Result<ConversationResetReceipt, BindingError> {
        super::service::require(caller)?;
        request.manager = caller.subject.clone();
        request.validate()?;
        self.store
            .reset_binding_conversation(request, enabled)
            .await
    }
}
