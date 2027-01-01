use super::*;

impl AdmittedConversationInputReceiver {
    pub async fn run<F, Fut>(mut self, mut handler: F)
    where
        F: FnMut(OwnedWork<ConversationInput>) -> Fut,
        Fut: Future<Output = Result<(), AdmittedError>>,
    {
        let mut cancelled = self.cancelled.clone();
        tokio::select! {
            biased;
            _ = async {
                loop {
                    if cancelled.latest() { return; }
                    if cancelled.changed().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                }
            } => (),
            _ = self.drive(&mut handler) => (),
        }
    }

    // formal: core — Form the exact reply from the original typed outcome after checking retained error ownership. | Tokio driver and counted ownership | Keep the original guard, invocation, reply and queue close order. | conversation_delivery_rules::delivery_route
    async fn drive<F, Fut>(&mut self, handler: &mut F)
    where
        F: FnMut(OwnedWork<ConversationInput>) -> Fut,
        Fut: Future<Output = Result<(), AdmittedError>>,
    {
        use AdmittedConversationSendOutcome::{Ambiguous, PreWriteFailure, WriteConfirmed};
        while let Some(mut pending) = self.pending.recv().await {
            let delivered = pending.delivered.as_mut().expect("pending delivery");
            let check = pending.guard.as_ref().map(|guard| {
                let class = match pending.input.as_deref() {
                    Some(
                        ConversationInput::Cancel | ConversationInput::PermissionAnswer { .. },
                    ) => IngressClass::Control,
                    _ => IngressClass::Data,
                };
                check_guard(&**guard, &self.policy, class)
            });
            match begin_write(delivered, &pending.state, pending.expires_at, check, || {
                AdmittedError::Unavailable(DELIVERY_EXPIRED)
            })
            .await
            {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    pending.finish(PreWriteFailure(error));
                    continue;
                }
            }
            let input = pending.input.take().expect("one input");
            let configuring = matches!(
                &*input,
                ConversationInput::Configure { .. }
                    | ConversationInput::RefreshContext { .. }
                    | ConversationInput::Steer(_)
            );
            let refreshing = matches!(&*input, ConversationInput::RefreshContext { .. });
            let prompt = matches!(
                &*input,
                ConversationInput::Prompt(_) | ConversationInput::RecoverablePrompt { .. }
            );
            let result = match handler(input).await {
                Err(error) if !error.belongs_to(&self.policy) => {
                    Err(AdmissionRefusal::InvalidPlan {
                        phase: "input outcome ownership",
                    }
                    .into())
                }
                result => result,
            };
            let status = match &result {
                Ok(()) => HandlerResult::Written,
                Err(AdmittedError::Unsupported(_)) => HandlerResult::Unsupported,
                Err(error) => match error.as_adapter() {
                    Some(AdapterError::Unsupported(_)) => HandlerResult::Unsupported,
                    Some(AdapterError::OperationIdentityConflict(_)) => {
                        HandlerResult::IdentityConflict
                    }
                    Some(AdapterError::PromptNotWritten(_)) => HandlerResult::PromptNotWritten,
                    _ => HandlerResult::Failure,
                },
            };
            let route = delivery_route(configuring, refreshing, prompt, status);
            let outcome = match result {
                Ok(()) => WriteConfirmed,
                Err(error)
                    if matches!(
                        route,
                        DeliveryRoute::RefuseAndContinue | DeliveryRoute::RefuseAndClose
                    ) =>
                {
                    PreWriteFailure(error)
                }
                Err(error) => Ambiguous(error),
            };
            pending.finish(outcome);
            if matches!(
                route,
                DeliveryRoute::RefuseAndClose | DeliveryRoute::AmbiguousAndClose
            ) {
                self.pending.close();
                break;
            }
        }
    }
}

async fn check_guard(
    guard: &dyn ConversationInputGuard,
    policy: &IngressOwnershipPolicy,
    class: IngressClass,
) -> Result<(), AdmittedError> {
    let storage = policy.admit(class, guard.admitted_plan()?)?;
    let scope = IngressWorkScope::new(storage);
    match scope.run(guard.check()).await.transpose() {
        Ok(_) => Ok(()),
        Err(error) => Err(error.into_shared_admitted()?.into()),
    }
}
