use utoipa::OpenApi as _;

#[cfg(not(test))]
pub use cma_api_rest::rest::openapi::agent_delegations;

#[cfg(test)]
#[path = "openapi/agent_manager_tests.rs"]
mod agent_manager_tests;

/// Focus the composed contract on Agent Manager operations.
pub fn agent_manager_document() -> serde_json::Value {
    cma_api_rest::rest::openapi::focused_document(
        document(),
        crate::responses::v2::CONTROL_RECEIPT_PATH,
    )
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(crate::pty::terminal))]
struct TerminalDoc;

/// Public resource and protocol OpenAPI operations in their serving order.
pub fn document() -> utoipa::openapi::OpenApi {
    #[cfg(test)]
    use crate::rest::openapi::assemble;
    #[cfg(not(test))]
    use cma_api_rest::rest::openapi::assemble;

    assemble(
        TerminalDoc::openapi(),
        crate::responses::document(),
        crate::agui::document(),
        crate::agent_v2::document(),
    )
}

#[cfg(test)]
#[path = "openapi/tests.rs"]
mod tests;
