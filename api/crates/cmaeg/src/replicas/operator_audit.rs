//! One secret-free completion event for every operator route invocation.
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::net::SocketAddr;

#[derive(Clone, Copy, Default)]
pub(super) enum Action {
    List,
    DryRun,
    Apply,
    Audit,
    Drain,
    Challenge,
    #[default]
    Unknown,
}
impl Action {
    pub fn parse(action: &str) -> Self {
        match action {
            "list" => Self::List,
            "dry_run" => Self::DryRun,
            "apply" => Self::Apply,
            "audit" => Self::Audit,
            _ => Self::Unknown,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::DryRun => "dry_run",
            Self::Apply => "apply",
            Self::Audit => "audit",
            Self::Drain => "drain",
            Self::Challenge => "challenge",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Metadata {
    pub action: Action,
    pub key_id: Option<u8>,
}
impl Metadata {
    pub fn response(self, response: impl IntoResponse) -> Response {
        let mut response = response.into_response();
        response.extensions_mut().insert(self);
        response
    }
}

pub(super) async fn record(
    State(route): State<&'static str>,
    request: Request,
    next: Next,
) -> Response {
    let correlation_id = uuid::Uuid::new_v4().to_string();
    let peer_ip = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(peer)| peer.ip().to_string())
        .unwrap_or_else(|| "unknown".into());
    let fallback = Metadata {
        action: if route.ends_with("/challenge") {
            Action::Challenge
        } else if route == super::drain::PATH {
            Action::Drain
        } else {
            Action::Unknown
        },
        key_id: None,
    };
    let rejection = super::operator_auth::reject_forwarded(request.headers());
    let forwarded = rejection.is_some();
    let mut response = match rejection {
        Some(response) => response,
        None => next.run(request).await,
    };
    let metadata = response
        .extensions_mut()
        .remove::<Metadata>()
        .unwrap_or(fallback);
    let status = response.status();
    let outcome = if forwarded {
        "rejected_forwarded"
    } else if status == StatusCode::UNAUTHORIZED {
        "rejected_auth"
    } else if status.is_server_error() {
        "failed_internal"
    } else if status.is_client_error() {
        "rejected_invalid_request"
    } else {
        "allowed"
    };
    let key_id = metadata
        .key_id
        .map(|id| id.to_string())
        .unwrap_or_else(|| "none".into());
    tracing::info!(
        target: "cmaeg::operator_audit",
        correlation_id = %correlation_id,
        route,
        action = metadata.action.as_str(),
        key_id,
        peer_ip,
        status = status.as_u16(),
        outcome,
    );
    response.headers_mut().insert(
        "x-operator-correlation-id",
        correlation_id
            .parse()
            .expect("UUID is a valid header value"),
    );
    response
}
