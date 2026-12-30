use utoipa::OpenApi as _;

#[cfg(not(test))]
pub use cma_api_rest::rest::openapi::agent_delegations;

mod agent_manager;
pub use agent_manager::document as agent_manager_document;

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
mod tests;
