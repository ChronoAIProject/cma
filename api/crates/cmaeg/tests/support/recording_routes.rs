#[path = "recording_admission.rs"]
mod adapter;
use adapter::Recording;
use axum::{
    extract::{Path, Request, State},
    response::Response,
    routing::post,
    Router,
};
use cmaeg::{http::problems::protocol_headers, ingress::IngressState};

pub mod callbacks {
    use super::*;

    pub async fn callback(
        state: State<IngressState>,
        id: Path<String>,
        request: Request,
    ) -> Response {
        cmaeg::http::callbacks::callback_with::<Recording>(state, id, request).await
    }

    pub fn router(state: IngressState) -> Router {
        cmaeg::telemetry::http::instrument(
            Router::new()
                .route("/v1/callbacks/{channel_id}", post(callback))
                .with_state(state)
                .layer(axum::middleware::from_fn(protocol_headers)),
        )
    }
}

pub mod telegram {
    use super::*;

    pub async fn callback(
        state: State<IngressState>,
        id: Path<String>,
        request: Request,
    ) -> Response {
        cmaeg::http::telegram::callback_with::<Recording>(state, id, request).await
    }

    pub fn router(state: IngressState) -> Router {
        cmaeg::telemetry::http::instrument(
            Router::new()
                .route("/v1/telegram/{channel_id}", post(callback))
                .with_state(state)
                .layer(axum::middleware::from_fn(protocol_headers)),
        )
    }
}

pub mod events {
    use super::*;
    pub use cmaeg::http::events::CustomIngressState;

    pub async fn receive_event(
        state: State<CustomIngressState>,
        id: Path<String>,
        request: Request,
    ) -> Response {
        cmaeg::http::events::receive_event_with::<Recording>(state, id, request).await
    }

    pub fn router(state: CustomIngressState) -> Router {
        cmaeg::telemetry::http::instrument(
            Router::new()
                .route("/v1/channels/{channel_id}/events", post(receive_event))
                .with_state(state)
                .layer(axum::middleware::from_fn(protocol_headers)),
        )
    }
}
