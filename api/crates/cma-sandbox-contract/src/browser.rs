pub use cma_runtime_wire::browser::{
    BrowserFrame, BrowserObservation, BrowserOperation, BrowserReceipt, BrowserRequest,
    BrowserState,
};

#[async_trait::async_trait]
pub trait BrowserAdapter: Send + Sync {
    // formal: no decision — Return the original fixed unsupported capability response.
    async fn browser_control(
        &self,
        _handle: &cma_runtime_wire::runtime::RuntimeHandle,
        _request: &cma_runtime_wire::browser_control::BrowserControlRequest,
    ) -> crate::Result<cma_runtime_wire::browser_control::BrowserControlReceipt> {
        Err(crate::AdapterError::Unsupported(
            "browser control is unavailable".into(),
        ))
    }

    async fn browser(
        &self,
        handle: &cma_runtime_wire::runtime::RuntimeHandle,
        request: &BrowserRequest,
    ) -> crate::Result<BrowserReceipt>;
}
