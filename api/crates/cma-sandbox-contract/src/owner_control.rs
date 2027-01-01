//! Optional routing of Agent control calls made by distributed Sandbox workers.
use crate::{
    wire::{v4, RequestFrame, ResponseFrame},
};
use cma_runtime_wire::runtime::RuntimeHandle;
use std::sync::{Arc, OnceLock, Weak};
use crate::owner_control_rules::owner_route_allowed;

#[async_trait::async_trait]
pub trait OwnerControlRouter: Send + Sync {
    /// None is reserved for an Agent not yet in durable custody (prepared pools).
    async fn route(
        &self,
        transport: &str,
        handle: &RuntimeHandle,
        request: &RequestFrame,
    ) -> Option<crate::Result<ResponseFrame>>;

    /// An owned slot's fenced companion operation must reach its current owner.
    // formal: no decision — Return the original unconditional unsupported fenced routing response.
    async fn route_v4(
        &self,
        _transport: &str,
        _handle: &RuntimeHandle,
        _request: &v4::ControlRequest,
    ) -> Option<crate::Result<v4::ControlResponse>> {
        Some(Err(crate::AdapterError::Unsupported(
            "fenced Agent owner routing is unavailable".into(),
        )))
    }
}

pub struct OwnerControlRoute {
    pub name: String,
    router: OnceLock<Weak<dyn OwnerControlRouter>>,
}

impl OwnerControlRoute {
    // formal: blocked — Allocate the original route and its empty weak registration. | Arc and OnceLock | Preserve the name and original absent registration. | owner_control::tests::owner_router_uses_exact_scope_and_original_weak_custody
    pub fn new(name: &str) -> Arc<Self> {
        Arc::new(Self {
            name: name.into(),
            router: OnceLock::new(),
        })
    }
    // formal: blocked — Install the single weak router or panic on a second registration. | OnceLock and Arc/Weak | Retain only weak custody of the original router. | owner_control::tests::owner_router_uses_exact_scope_and_original_weak_custody
    pub fn install(&self, router: Arc<dyn OwnerControlRouter>) {
        assert!(
            self.router.set(Arc::downgrade(&router)).is_ok(),
            "control router installed twice"
        );
    }
    // formal: blocked — Dispatch only for the original Agent target without an active local owner. | Tokio task local and Weak | Hold the upgraded original router for the awaited dispatch. | owner_control::tests::owner_router_uses_exact_scope_and_original_weak_custody
    pub async fn route(
        &self,
        handle: &RuntimeHandle,
        request: &RequestFrame,
    ) -> Option<crate::Result<ResponseFrame>> {
        let target = agent_target(request);
        let owner_present = target.and_then(|_| crate::owner_protocol::current_authority()).is_some();
        if !owner_route_allowed(target, owner_present) {
            return None;
        }
        match self.router.get().and_then(Weak::upgrade) {
            Some(router) => router.route(&self.name, handle, request).await,
            None => Some(Err(crate::AdapterError::Unavailable(
                "Agent owner router unavailable".into(),
            ))),
        }
    }

    // formal: blocked — Route the actual fenced Agent target only without current local authority. | Tokio task local and Weak | Dispatch the same original request to the same upgraded router. | owner_control::tests::owner_router_uses_exact_scope_and_original_weak_custody
    pub async fn route_v4(
        &self,
        handle: &RuntimeHandle,
        request: &v4::ControlRequest,
    ) -> Option<crate::Result<v4::ControlResponse>> {
        let target = v4_agent_target(request);
        let owner_present = target.and_then(|_| crate::owner_protocol::current_authority()).is_some();
        if !owner_route_allowed(target, owner_present) {
            return None;
        }
        match self.router.get().and_then(Weak::upgrade) {
            Some(router) => router.route_v4(&self.name, handle, request).await,
            None => Some(Err(crate::AdapterError::Unavailable(
                "Agent owner router unavailable".into(),
            ))),
        }
    }
}

pub use cma_runtime_wire::wire::{agent_target, v4_agent_target};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{error::AdapterError, owner_protocol::{scope, test_support::TestAuthority}};
    use cma_runtime_wire::{
        agent::AgentSlot, runtime::RuntimeCredential,
        browser_control::{BrowserControlCommand, BrowserControlRequest},
        wire::FencedRequest,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Router(AtomicUsize);
    #[async_trait::async_trait]
    impl OwnerControlRouter for Router {
        async fn route(&self, name: &str, _: &RuntimeHandle, _: &RequestFrame)
            -> Option<crate::Result<ResponseFrame>> {
            assert_eq!(name, "fixture");
            self.0.fetch_add(1, Ordering::Relaxed);
            Some(Err(AdapterError::Rejected("fixture route".into())))
        }

        async fn route_v4(&self, name: &str, _: &RuntimeHandle, _: &v4::ControlRequest)
            -> Option<crate::Result<v4::ControlResponse>> {
            assert_eq!(name, "fixture");
            self.0.fetch_add(1, Ordering::Relaxed);
            Some(Err(AdapterError::Rejected("fixture fenced route".into())))
        }
    }

    #[tokio::test]
    async fn owner_router_uses_exact_scope_and_original_weak_custody() {
        let route = OwnerControlRoute::new("fixture");
        let handle = RuntimeHandle::new("runtime-fixture");
        let agent = RequestFrame::BrowserControl(BrowserControlRequest {
            sandbox_id: "sandbox".into(),
            runtime_generation: 1,
            boot_id: "boot".into(),
            agent_id: AgentSlot::new("agent"),
            context_id: None,
            actor: "actor".into(),
            client_id: "client".into(),
            command: BrowserControlCommand::Status,
            operation_id: None,
            expected_revision: None,
            lease_token: None,
            input: None,
        });
        let stop = v4::ControlRequest::StopAgent(FencedRequest {
            authority_fence: 1,
            request: v4::StopAgentPayload {
                rt_op_id: "stop".into(),
                slot: AgentSlot::new("agent"),
            },
            provenance: None,
            startup_access_tool: None,
        });
        let rotate = v4::ControlRequest::RotateCredential(FencedRequest {
            authority_fence: 1,
            request: v4::RotateCredentialPayload {
                rt_op_id: "rotate".into(),
                credential: v4::CredentialPlan {
                    value: RuntimeCredential::new("fixture"),
                    custody_generation: None,
                    github_route: None,
                },
            },
            provenance: None,
            startup_access_tool: None,
        });

        assert!(route.route(&handle, &RequestFrame::Resources).await.is_none());
        assert!(route.route_v4(&handle, &rotate).await.is_none());
        assert_eq!(route.route(&handle, &agent).await, Some(Err(AdapterError::Unavailable(
            "Agent owner router unavailable".into()
        ))));
        let router = Arc::new(Router(AtomicUsize::new(0)));
        route.install(router.clone());
        scope(TestAuthority::new(2), async {
            assert!(route.route(&handle, &agent).await.is_none());
            assert!(route.route_v4(&handle, &stop).await.is_none());
        }).await;
        assert_eq!(router.0.load(Ordering::Relaxed), 0);
        assert_eq!(route.route(&handle, &agent).await, Some(Err(AdapterError::Rejected(
            "fixture route".into()
        ))));
        assert_eq!(route.route_v4(&handle, &stop).await, Some(Err(AdapterError::Rejected(
            "fixture fenced route".into()
        ))));
        assert_eq!(router.0.load(Ordering::Relaxed), 2);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| route.install(router.clone()))).is_err());
        drop(router);
        assert_eq!(route.route_v4(&handle, &stop).await, Some(Err(AdapterError::Unavailable(
            "Agent owner router unavailable".into()
        ))));
    }
}
