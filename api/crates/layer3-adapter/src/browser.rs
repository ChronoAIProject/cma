pub use cma_runtime_wire::browser::{
    BrowserFrame, BrowserObservation, BrowserOperation, BrowserReceipt, BrowserRequest,
    BrowserState,
};

#[async_trait::async_trait]
pub trait BrowserAdapter: Send + Sync {
    async fn browser_control(
        &self,
        _handle: &crate::RuntimeHandle,
        _request: &crate::BrowserControlRequest,
    ) -> crate::Result<crate::BrowserControlReceipt> {
        Err(crate::AdapterError::Unsupported(
            "browser control is unavailable".into(),
        ))
    }

    async fn browser(
        &self,
        handle: &crate::RuntimeHandle,
        request: &BrowserRequest,
    ) -> crate::Result<BrowserReceipt>;
}
