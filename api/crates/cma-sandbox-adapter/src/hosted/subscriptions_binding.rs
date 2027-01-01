use super::{HostedSubscriptionBinding, HostedSubscriptionSource};
use crate::ingress_budget::{
    sizing, AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy, SharedOwned,
};
use crate::{AgentSlot, RuntimeHandle};
use futures_util::{
    future::{BoxFuture, Shared},
    FutureExt as _,
};
use serde_json::Value;
use std::sync::OnceLock;

pub(in crate::hosted) struct NativeLogin(Shared<BoxFuture<'static, bool>>);

#[async_trait::async_trait]
impl crate::ConversationInputGuard for NativeLogin {
    async fn check(&self) -> crate::Result<()> {
        if self.0.clone().await {
            Ok(())
        } else {
            Err(crate::AdapterError::Rejected(
                "subscription login was not confirmed".into(),
            ))
        }
    }
}

pub(in crate::hosted) enum SubscriptionBinding {
    Legacy(HostedSubscriptionBinding, OnceLock<NativeLogin>),
    Admitted(AdmittedSubscriptionBinding),
}

#[derive(Clone)]
pub(in crate::hosted) struct AdmittedSubscriptionBinding(SharedOwned<Binding>);

pub(super) struct Binding {
    pub(super) source: SharedOwned<dyn HostedSubscriptionSource>,
    pub(super) sandbox_id: String,
    pub(super) runtime: RuntimeHandle,
    pub(super) agent: AgentSlot,
}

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
        self.0.belongs_to(policy) && self.0.source.belongs_to(policy)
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
        match self {
            Self::Legacy(_, login) => Some(login.get()?),
            Self::Admitted(_) => None,
        }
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
        if let (true, Self::Legacy(binding, login)) = (pinned_prompt, self) {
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
            if !matches!(&credential, super::HostedSubscriptionCredential::Connected {
                access_token, account_id, ..
            } if !access_token.expose().is_empty() && !account_id.is_empty())
            {
                return Err(crate::AdapterError::AccessRevoked);
            }
            drop(credential);
            let waiting = bridge.begin(method, serde_json::json!({})).await?;
            let confirmed = async move {
                waiting.await.is_ok_and(|frame| {
                    frame.get("error").is_none()
                        && frame.get("result").is_some_and(Value::is_object)
                })
            }
            .boxed()
            .shared();
            login.set(NativeLogin(confirmed)).map_err(|_| {
                crate::AdapterError::Rejected("duplicate subscription login".into())
            })?;
            return Ok(());
        }
        bridge.call(method, serde_json::json!({})).await.map(|_| ())
    }

    pub(in crate::hosted) async fn credential(&self, params: &Value) -> crate::Result<Value> {
        match self {
            Self::Legacy(binding, _) => binding.credential(params).await,
            Self::Admitted(_) => Err(crate::AdapterError::Unsupported(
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
        match self {
            Self::Admitted(binding) => binding.reply_admitted(id, params, policy),
            Self::Legacy(..) => Err(invalid_owner().into()),
        }
    }
}

impl From<HostedSubscriptionBinding> for SubscriptionBinding {
    fn from(binding: HostedSubscriptionBinding) -> Self {
        Self::Legacy(binding, OnceLock::new())
    }
}

impl From<AdmittedSubscriptionBinding> for SubscriptionBinding {
    fn from(binding: AdmittedSubscriptionBinding) -> Self {
        Self::Admitted(binding)
    }
}

#[cfg(test)]
#[path = "subscriptions_binding_tests.rs"]
mod tests;
