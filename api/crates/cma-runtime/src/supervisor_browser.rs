use cma_runtime::browser_policy::{
    browser_evict, browser_launch, browser_needs_start, browser_runtime_matches, BrowserLaunch,
};
use cma_runtime::decisions::safe_component;

use super::*;
use cma_runtime_wire::browser::{
    BrowserObservation, BrowserOperation, BrowserReceipt, BrowserRequest, BrowserState,
};

impl Supervisor {
    // formal: core — Check exact runtime binding before wire and slot admission, then use the credentialed mediator. | browser_policy::browser_runtime_matches
    pub(super) async fn browser_control(
        &self,
        request: cma_runtime_wire::browser_control::BrowserControlRequest,
    ) -> Result<ResponseFrame> {
        if !browser_runtime_matches(
            request.sandbox_id.as_bytes(),
            self.config.sandbox_id.as_bytes(),
            request.runtime_generation,
            self.config.generation,
            request.boot_id.as_bytes(),
            self.boot_id.as_bytes(),
        ) || !request.valid()
            || !safe_component(request.agent_id.as_str().as_bytes())
        {
            return Err(RuntimeError::rejected(
                "browser_identity",
                "Browser control identity is invalid",
            ));
        }
        self.require_credentialed().await?;
        let _operation = self.operation_gate.write().await;
        self.mutations.require_serving().await?;
        let mut browsers = self.browsers.lock().await;
        let browser = browsers.get_mut(&request.agent_id).ok_or_else(|| {
            RuntimeError::rejected("browser_unsupported", "Browser control is unavailable")
        })?;
        let result = browser.control(&request).await;
        if browser_evict(browser.transport_closed(), false, false) {
            browsers.remove(&request.agent_id);
        }
        Ok(ResponseFrame::BrowserControl(result?))
    }

    // formal: core — Apply exact runtime binding, Agent and capacity admission, and post-response mediator retention. | browser_policy::browser_runtime_matches
    pub(super) async fn browser(&self, request: BrowserRequest) -> Result<ResponseFrame> {
        if !browser_runtime_matches(
            request.sandbox_id.as_bytes(),
            self.config.sandbox_id.as_bytes(),
            request.runtime_generation,
            self.config.generation,
            request.boot_id.as_bytes(),
            self.boot_id.as_bytes(),
        ) || !safe_component(request.agent_id.as_str().as_bytes())
        {
            return Err(RuntimeError::rejected(
                "browser_identity",
                "Browser request names a different runtime",
            ));
        }
        self.require_credentialed().await?;
        let _operation = self.operation_gate.write().await;
        self.mutations.require_serving().await?;
        let mut browsers = self.browsers.lock().await;
        if browser_needs_start(
            request.operation == BrowserOperation::Enable,
            browsers.contains_key(&request.agent_id),
        ) {
            let agent_present = self.agents.read().await.contains_key(&request.agent_id)
                || self
                    .dormant_slots
                    .read()
                    .await
                    .contains_key(&request.agent_id);
            match browser_launch(agent_present, browsers.len()) {
                BrowserLaunch::AgentAbsent => {
                    return Err(RuntimeError::rejected(
                        "browser_agent_absent",
                        "Browser enablement requires a running Agent",
                    ));
                }
                BrowserLaunch::Capacity => {
                    return Err(RuntimeError::rejected(
                        "browser_capacity",
                        "Only one Agent browser may be enabled in this Sandbox",
                    ));
                }
                BrowserLaunch::Start => {}
            }
            let browser = crate::browser::Browser::start(
                &self.config,
                &self.boot_id,
                request.agent_id.as_str(),
            )
            .await?;
            browsers.insert(request.agent_id.clone(), browser);
        }
        let observation = if let Some(browser) = browsers.get_mut(&request.agent_id) {
            let result = browser.exchange(&request).await;
            if browser_evict(
                browser.transport_closed(),
                request.operation == BrowserOperation::Disable,
                result.is_ok(),
            ) {
                browsers.remove(&request.agent_id);
            }
            result?
        } else {
            BrowserObservation::idle(BrowserState::NotEnabled)
        };
        Ok(ResponseFrame::Browser(BrowserReceipt {
            agent_id: request.agent_id,
            boot_id: self.boot_id.clone(),
            observation,
        }))
    }
}
