//! Subscription sign-in caller checks and the owner key inventory port.

use std::sync::Arc;

use cma_types::SubjectId;

use crate::rules::{subscription_caller_plan, SubscriptionCallerPlan};

#[async_trait::async_trait]
pub trait SubscriptionKeyStore: Send + Sync {
    /// Only a complete, consistent owner inventory can establish an external key.
    async fn outside_sandboxes(&self, owner: &SubjectId, id: &str, hash: &str)
        -> bool;
}

#[derive(Clone)]
pub struct SubscriptionSignIn {
    service: &'static str,
    keys: Arc<dyn SubscriptionKeyStore>,
}

impl SubscriptionSignIn {
    // formal: no decision — Store the supplied service and key inventory port.
    pub fn new(service: &'static str, keys: Arc<dyn SubscriptionKeyStore>) -> Self {
        Self { service, keys }
    }

    // formal: no decision — Return the configured service identity.
    pub fn service(&self) -> &'static str {
        self.service
    }

    // formal: blocked — ApprovalOrigin reads Tokio task-local auth evidence and the async key inventory applies subscription_caller_plan. | subscription_caller_plan_preserves_port_arguments
    pub async fn permits(&self, owner: &SubjectId, service: &str) -> bool {
        use layer2_core::sandbox::agent_io::ApprovalOrigin;

        let required = service == self.service;
        let origin = if required {
            ApprovalOrigin::current()
        } else {
            None
        };
        let (person, key_id, digest) = match &origin {
            Some(ApprovalOrigin::Person) => (true, None, None),
            Some(ApprovalOrigin::AgentKey { id, sha256 }) => {
                (false, id.as_deref(), sha256.as_deref())
            }
            None => (false, None, None),
        };
        match subscription_caller_plan(self.service, service, person, key_id, digest) {
            SubscriptionCallerPlan::Allow => true,
            SubscriptionCallerPlan::Refuse => false,
            SubscriptionCallerPlan::CheckOutside(id, digest) => {
                self.keys.outside_sandboxes(owner, id, digest).await
            }
        }
    }
}
