//! Optional routing of Agent control calls made by distributed Sandbox workers.
use crate::{
    wire::{v4, RequestFrame, ResponseFrame},
    RuntimeHandle,
};
use std::sync::{Arc, OnceLock, Weak};

pub type ControlRoutes = Vec<(
    Arc<OwnerControlRoute>,
    Arc<dyn crate::hosted::HostedControlTransport>,
)>;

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
    pub fn new(name: &str) -> Arc<Self> {
        Arc::new(Self {
            name: name.into(),
            router: OnceLock::new(),
        })
    }
    pub fn install(&self, router: Arc<dyn OwnerControlRouter>) {
        assert!(
            self.router.set(Arc::downgrade(&router)).is_ok(),
            "control router installed twice"
        );
    }
    pub async fn route(
        &self,
        handle: &RuntimeHandle,
        request: &RequestFrame,
    ) -> Option<crate::Result<ResponseFrame>> {
        if agent_target(request).is_none() || crate::owner_protocol::current_authority().is_some() {
            return None;
        }
        match self.router.get().and_then(Weak::upgrade) {
            Some(router) => router.route(&self.name, handle, request).await,
            None => Some(Err(crate::AdapterError::Unavailable(
                "Agent owner router unavailable".into(),
            ))),
        }
    }

    pub async fn route_v4(
        &self,
        handle: &RuntimeHandle,
        request: &v4::ControlRequest,
    ) -> Option<crate::Result<v4::ControlResponse>> {
        if v4_agent_target(request).is_none()
            || crate::owner_protocol::current_authority().is_some()
        {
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

pub fn agent_target(request: &RequestFrame) -> Option<&str> {
    Some(match request {
        RequestFrame::UploadAgentAttachment(request) => request.request.agent_id.as_str(),
        RequestFrame::Browser(request) => request.agent_id.as_str(),
        RequestFrame::BrowserControl(request) => request.agent_id.as_str(),
        _ => return None,
    })
}

pub fn v4_agent_target(request: &v4::ControlRequest) -> Option<&str> {
    Some(match request {
        v4::ControlRequest::PrepareAgentResources(request) => {
            request.request.resources.agent_id.as_str()
        }
        v4::ControlRequest::RestartAgent(request) => request.request.agent.agent_id.as_str(),
        v4::ControlRequest::StopAgent(request) => request.request.slot.as_str(),
        v4::ControlRequest::InstallSkill(request) => request.request.install.agent_id.as_str(),
        v4::ControlRequest::RotateCredential(_) => return None,
    })
}
