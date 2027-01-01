use crate::ingress_budget::diagnostic::text;

use crate::{AgentSlot, RuntimeHandle};
use crate::hosted_subscription_owner;
pub use hosted_subscription_owner::HostedSubscriptionCredential;

#[path = "subscriptions_reply_caller.rs"]
mod reply;

#[path = "subscriptions_binding_caller.rs"]
mod binding;
pub(super) use binding::{AdmittedSubscriptionBinding, SubscriptionBinding};

#[async_trait::async_trait]
pub trait HostedSubscriptionSource: Send + Sync {
    /// Refuse unsupported sources before the legacy async-trait method can box
    /// its future. Implementations admit response decode, credential copies and
    /// all working overlap before constructing them, under this same policy.
    // formal: no decision — Return the original fixed unsupported-source refusal before any transport work.
    fn credential_admitted<'a>(
        &'a self,
        _sandbox_id: &'a str,
        _runtime: &'a RuntimeHandle,
        _agent: &'a AgentSlot,
        _force_refresh: bool,
        _previous_account: Option<&'a str>,
        _policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<
        crate::ingress_budget::AdmittedOperation<'a, HostedSubscriptionCredential>,
        crate::ingress_budget::AdmittedError,
    > {
        Err(crate::ingress_budget::AdmittedError::Unsupported(
            "subscription source has no admitted credential implementation",
        ))
    }

    async fn credential(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        agent: &AgentSlot,
        force_refresh: bool,
        previous_account: Option<&str>,
    ) -> crate::Result<HostedSubscriptionCredential>;
}

#[cfg(test)]
#[path = "subscriptions_admission_tests.rs"]
mod admission_tests;

pub(super) type HostedSubscriptionBinding = hosted_subscription_owner::HostedSubscriptionBinding<dyn HostedSubscriptionSource>;

impl hosted_subscription_owner::LegacySubscriptionSource for dyn HostedSubscriptionSource + '_ {
    type Error = crate::AdapterError;

    // formal: no decision — Forward the existing provider future directly.
    fn credential<'a>(
        &'a self,
        sandbox_id: &'a str,
        runtime: &'a RuntimeHandle,
        agent: &'a AgentSlot,
        force_refresh: bool,
        previous_account: Option<&'a str>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::Result<HostedSubscriptionCredential>> + Send + 'a>> {
        HostedSubscriptionSource::credential(self, sandbox_id, runtime, agent, force_refresh, previous_account)
    }

    // formal: no decision — Return the original fixed account refusal.
    fn invalid_account() -> crate::AdapterError {
        crate::AdapterError::Rejected(text("invalid subscription account boundary"))
    }

    // formal: no decision — Return the original fixed Warm refusal.
    fn warm_unavailable() -> crate::AdapterError {
        crate::AdapterError::Rejected(text("warm sandbox has no user subscription"))
    }
}
