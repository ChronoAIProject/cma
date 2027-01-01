use super::{HostedSubscriptionBinding, HostedSubscriptionSource};
use crate::ingress_budget::{
    sizing, AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy, SharedOwned,
};
use crate::{AgentSlot, RuntimeHandle};
use cma_sandbox_adapter::{
    hosted_subscription_binding::{self, NativeLogin, SubscriptionBinding as BindingState},
    hosted_subscription_policy::{subscription_binding_owned, subscription_login_credential_allowed, subscription_login_reply_allowed},
};
use serde_json::Value;
use std::sync::OnceLock;

#[async_trait::async_trait]
impl crate::ConversationInputGuard for NativeLogin {
    // formal: blocked — Await the already-held login confirmation. | Futures Shared and typed refusal | Keep the same confirmation future and original refusal text. | hosted::acp::tests::backpressure_tests::retained_rejoin_tests::subscription_tests::subscription_recovery_holds_new_work_until_native_login_but_allows_stop
    async fn check(&self) -> crate::Result<()> {
        if self.confirmed().await {
            Ok(())
        } else {
            Err(crate::AdapterError::Rejected(
                "subscription login was not confirmed".into(),
            ))
        }
    }
}

#[repr(transparent)]
pub(in crate::hosted) struct SubscriptionBinding(
    BindingState<HostedSubscriptionBinding, AdmittedSubscriptionBinding>,
);

#[derive(Clone)]
pub(in crate::hosted) struct AdmittedSubscriptionBinding(SharedOwned<Binding>);

pub(super) type Binding = hosted_subscription_binding::Binding<SharedOwned<dyn HostedSubscriptionSource>>;

impl AdmittedSubscriptionBinding {
    /// Own new identity copies before allocation. The caller retains its input
    /// storage separately; the source must already own its allocation and data.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "admitted producers are supplied by the transport package"
        )
    )]
    pub(in crate::hosted) fn new(
        policy: &IngressOwnershipPolicy,
        source: SharedOwned<dyn HostedSubscriptionSource>,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        agent: &AgentSlot,
    ) -> Result<Self, AdmissionRefusal> {
        if !source.belongs_to(policy) {
            return Err(invalid_owner());
        }
        let storage = policy.admit(
            IngressClass::Data,
            AllocationPlan::checked(
                "subscription binding",
                &[
                    sizing::shared_owner_bytes::<Binding>(),
                    sandbox_id.len(),
                    runtime.as_str().len(),
                    agent.as_str().len(),
                ],
            )?,
        )?;
        Ok(Self(storage.initialize(|| Binding {
            source,
            sandbox_id: sandbox_id.to_owned(),
            runtime: RuntimeHandle(runtime.as_str().to_owned()),
            agent: AgentSlot(agent.as_str().to_owned()),
        })))
    }

    pub(in crate::hosted) fn belongs_to(&self, policy: &IngressOwnershipPolicy) -> bool {
        let owner = self.0.belongs_to(policy);
        let source = owner.then(|| self.0.source.belongs_to(policy));
        subscription_binding_owned(owner, source)
    }

    pub(super) fn value(&self) -> &Binding {
        &self.0
    }
}

fn invalid_owner() -> AdmissionRefusal {
    AdmissionRefusal::InvalidPlan {
        phase: "subscription binding ownership",
    }
}

impl SubscriptionBinding {
    pub(in crate::hosted) fn input_readiness(&self) -> Option<&dyn crate::ConversationInputGuard> {
        self.0.input_readiness().map(|login| login as &dyn crate::ConversationInputGuard)
    }

    pub(in crate::hosted) async fn authenticate(
        &self,
        bridge: &crate::hosted::acp::Bridge,
        pinned_prompt: bool,
    ) -> crate::Result<()> {
        let method = "cma/codex/authenticate";
        // Native credential requests and replies share the retained journal.
        // Verify access before replay, but let the recorder free space before
        // requiring the native login confirmation for subsequent input.
        if let Some((binding, login)) = self.0.deferred_login(pinned_prompt) {
            let credential = binding
                .source
                .credential(
                    &binding.sandbox_id,
                    &binding.runtime,
                    &binding.agent,
                    false,
                    None,
                )
                .await?;
            let observed = match &credential {
                super::HostedSubscriptionCredential::Connected { access_token, account_id, .. } =>
                    Some((access_token.expose().len(), account_id.len())),
                super::HostedSubscriptionCredential::Warm => None,
            };
            if !subscription_login_credential_allowed(observed) {
                return Err(crate::AdapterError::AccessRevoked);
            }
            drop(credential);
            let waiting = bridge.begin(method, serde_json::json!({})).await?;
            let confirmed = async move {
                waiting.await.is_ok_and(|frame| {
                    let error = frame.get("error").is_some();
                    let result = (!error).then(|| frame.get("result").is_some_and(Value::is_object));
                    subscription_login_reply_allowed(error, result)
                })
            };
            login.set(NativeLogin::new(confirmed)).map_err(|_| {
                crate::AdapterError::Rejected("duplicate subscription login".into())
            })?;
            return Ok(());
        }
        bridge.call(method, serde_json::json!({})).await.map(|_| ())
    }

    pub(in crate::hosted) async fn credential(&self, params: &Value) -> crate::Result<Value> {
        match &self.0 {
            BindingState::Legacy(binding, _) => binding.credential(params).await,
            BindingState::Admitted(_) => Err(crate::AdapterError::Unsupported(
                crate::ingress_budget::diagnostic::text(
                    "admitted subscription binding requires an ownership policy",
                ),
            )),
        }
    }

    pub(super) fn reply_admitted<'a>(
        &'a self,
        id: &'a Value,
        params: &'a Value,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, crate::hosted::retained_json::JsonFrame>, AdmittedError> {
        match &self.0 {
            BindingState::Admitted(binding) => binding.reply_admitted(id, params, policy),
            BindingState::Legacy(..) => Err(invalid_owner().into()),
        }
    }
}

impl From<HostedSubscriptionBinding> for SubscriptionBinding {
    fn from(binding: HostedSubscriptionBinding) -> Self {
        Self(BindingState::Legacy(binding, OnceLock::new()))
    }
}

impl From<AdmittedSubscriptionBinding> for SubscriptionBinding {
    fn from(binding: AdmittedSubscriptionBinding) -> Self {
        Self(BindingState::Admitted(binding))
    }
}

#[cfg(test)]
#[path = "subscriptions_binding_tests.rs"]
mod tests;
