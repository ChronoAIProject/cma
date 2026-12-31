//! Agent conversations projected into AG-UI. Threads are created through REST.

use crate::{InterfaceProfile, Operation};
use axum::{
    routing::{get, post},
    Router,
};

mod capabilities;
#[cfg(test)]
mod completion_tests;
mod events;
mod launch_companion;
#[cfg(test)]
mod launch_fixture;
mod live;
#[cfg(test)]
mod plan_tests;
mod replay;
mod run;
mod sandbox_companion;
#[cfg(test)]
pub(crate) mod tests;

pub use launch_companion::{launch_companion_router, LaunchCompanionState};

/// OpenAPI operations and schemas supplied to the public interface assembly.
// formal: no decision — Register the original operations and schema.
pub fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    #[derive(OpenApi)]
    #[openapi(paths(
        capabilities::declare,
        run::run,
        run::receipt,
        replay::replay,
        sandbox_companion::snapshot
    ))]
    struct Api;
    Api::openapi()
}

#[cfg(test)]
mod launch_companion_tests;

// formal: no decision — Register the original AG-UI routes.
pub fn router(state: crate::AgentConversationState) -> Router {
    Router::new()
        .route("/api/v1/agui/capabilities", get(capabilities::declare))
        .route("/api/v1/agui/run", post(run::run))
        .route(
            "/api/v1/agui/run/receipt",
            post(run::receipt).layer(axum::middleware::map_response(
                crate::conversation::commands::no_store_receipt,
            )),
        )
        .route("/api/v1/agui/events", get(replay::replay))
        .route(
            "/api/v1/agui/agents/{id}/sandbox",
            get(sandbox_companion::snapshot),
        )
        .with_state(state)
}

pub struct AguiInterface;

impl InterfaceProfile for AguiInterface {
    // formal: no decision — Return the fixed agui profile identifier.
    fn interface_id(&self) -> &'static str {
        "ag-ui"
    }

    // formal: no decision — Return the profile's static operation list.
    fn operations(&self) -> &'static [Operation] {
        &[
            Operation::Discover,
            Operation::SendAgentInput,
            Operation::StreamAgentEvents,
            Operation::ResolveAgentApproval,
            Operation::InterruptAgent,
            Operation::SteerAgent,
            Operation::ReadAgentUsage,
        ]
    }
}
