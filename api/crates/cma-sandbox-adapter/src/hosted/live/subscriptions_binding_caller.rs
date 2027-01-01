use super::{HostedSubscriptionBinding, HostedSubscriptionSource};
use crate::hosted::live::source_ownership::HostedOwned;
use crate::ingress_budget::{
    sizing, AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy, SharedOwned,
};
use crate::{AgentSlot, RuntimeHandle};
use crate::{
    hosted_subscription_binding::{self, NativeLogin, SubscriptionBinding as BindingState},
    hosted_subscription_policy::{subscription_binding_owned, subscription_login_credential_allowed, subscription_login_reply_allowed, subscription_legacy_lane, subscription_admitted_lane},
};
use serde_json::Value;
use std::sync::OnceLock;

#[repr(transparent)]
pub(in crate::hosted::live) struct SubscriptionBinding(
    BindingState<HostedSubscriptionBinding, AdmittedSubscriptionBinding>,
);

#[derive(Clone)]
pub(in crate::hosted::live) struct AdmittedSubscriptionBinding(SharedOwned<Binding>);

pub(super) type Binding = hosted_subscription_binding::Binding<HostedOwned<dyn HostedSubscriptionSource>>;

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
    // formal: blocked — Admit the original source and identity allocation before construction. | Counted policy and storage allocation | Require the actual source owner before constructing the original binding. | hosted::live::subscriptions::binding::tests::binding_refuses_pressure_and_foreign_ownership_before_copying
    pub(in crate::hosted::live) fn new(
        policy: &IngressOwnershipPolicy,
        source: HostedOwned<dyn HostedSubscriptionSource>,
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

    // formal: blocked — Check the actual binding and source owners in their original order. | Counted Arc custody | Use the observed owner and lazy source result through subscription_binding_owned. | hosted::live::subscriptions::binding::tests::binding_rejects_a_different_attachment_on_the_same_root
    pub(in crate::hosted::live) fn belongs_to(&self, policy: &IngressOwnershipPolicy) -> bool {
        let owner = self.0.belongs_to(policy);
        let source = owner.then(|| self.0.source.belongs_to(policy));
        subscription_binding_owned(owner, source)
    }

    // formal: no decision — Borrow the same owned binding.
    pub(super) fn value(&self) -> &Binding {
        &self.0
    }
}

// formal: no decision — Construct the fixed binding ownership refusal.
fn invalid_owner() -> AdmissionRefusal {
    AdmissionRefusal::InvalidPlan {
        phase: "subscription binding ownership",
    }
}

impl SubscriptionBinding {
    // formal: no decision — Borrow the original optional pending input guard.
    pub(in crate::hosted::live) fn input_readiness(&self) -> Option<&dyn crate::ConversationInputGuard> {
        self.0.input_readiness().map(|login| login as &dyn crate::ConversationInputGuard)
    }

    // formal: blocked — Verify the original credential before deferred login, then record only the confirmed reply. | Async provider credential, JSON reply and OnceLock | Use the checked credential and reply observations and original deferred lane before installing the shared confirmation. | hosted::live::acp::tests::backpressure_tests::retained_rejoin_tests::subscription_tests::subscription_recovery_holds_new_work_until_native_login_but_allows_stop
    pub(in crate::hosted::live) async fn authenticate(
        &self,
        bridge: &crate::hosted::live::acp::Bridge,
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

    // formal: blocked — Dispatch the legacy credential request only from its actual source. | Async provider source and error conversion | Use subscription_legacy_lane and retain the same request and refusal. | hosted::live::subscriptions::reply::tests::legacy_binding_preserves_the_original_source_without_an_admitted_port
    pub(in crate::hosted::live) async fn credential(&self, params: &Value) -> crate::Result<Value> {
        let source = match &self.0 {
            BindingState::Legacy(binding, _) => Ok(binding),
            BindingState::Admitted(binding) => Err(binding),
        };
        let binding = subscription_legacy_lane(source).map_err(|reason| {
            crate::AdapterError::Unsupported(crate::ingress_budget::diagnostic::text(reason))
        })?;
        binding.credential(params).await
    }

    // formal: blocked — Dispatch the admitted credential request only from its actual source. | Admitted provider future and policy | Use subscription_admitted_lane and retain the original owner and input. | hosted::live::subscriptions::binding::tests::a_legacy_binding_cannot_invoke_an_admitted_source_operation
    pub(super) fn reply_admitted<'a>(
        &'a self,
        id: &'a Value,
        params: &'a Value,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, crate::hosted::live::retained_json::JsonFrame>, AdmittedError> {
        let source = match &self.0 {
            BindingState::Legacy(binding, _) => Ok(binding),
            BindingState::Admitted(binding) => Err(binding),
        };
        let binding = subscription_admitted_lane(source)
            .map_err(|phase| AdmissionRefusal::InvalidPlan { phase })?;
        binding.reply_admitted(id, params, policy)
    }
}

impl From<HostedSubscriptionBinding> for SubscriptionBinding {
    // formal: no decision — Retain the supplied binding with a fresh confirmation slot.
    fn from(binding: HostedSubscriptionBinding) -> Self {
        Self(BindingState::Legacy(binding, OnceLock::new()))
    }
}

impl From<AdmittedSubscriptionBinding> for SubscriptionBinding {
    // formal: no decision — Retain the supplied admitted binding.
    fn from(binding: AdmittedSubscriptionBinding) -> Self {
        Self(BindingState::Admitted(binding))
    }
}

#[cfg(test)]
#[path = "subscriptions_binding_tests.rs"]
mod tests;
