//! Master-key operator requests; no downstream transport authority.
use super::{
    operator_audit::{Action, Metadata},
    unresolved::{Failure, Operator, Request},
    Error,
};
use axum::{
    body::Bytes,
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use cmaeg_core::seal::{open_connection, seal_connection, MasterKeyRing};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, sync::Arc};

#[cfg(test)]
pub(crate) use super::operator_auth::{challenge_request, ticket as ticket_v2, Challenge};

pub(crate) const PATH: &str = "/internal/replicas/unresolved";
pub(crate) const CHALLENGE_PATH: &str = "/internal/replicas/unresolved/challenge";
const PURPOSE: &str = "cmaeg_replica_operator_v1";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Command {
    pub action: String,
    pub request: Option<Request>,
    pub audit: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    purpose: String,
    deployment: String,
    port: u16,
    path: String,
    method: String,
    body: String,
    issued_at: i64,
    expires_at: i64,
}
#[derive(Clone)]
struct Control {
    operator: Operator,
    auth: Authorization,
}
#[derive(Clone)]
struct Authorization {
    keys: Arc<MasterKeyRing>,
    deployment: String,
    port: u16,
    v2: super::operator_auth::Verifier,
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(crate) fn ticket(
    keys: &MasterKeyRing,
    origin: &str,
    port: u16,
    body: &[u8],
    now: i64,
) -> Result<String, Error> {
    let ticket = Ticket {
        purpose: PURPOSE.into(),
        deployment: digest(origin.as_bytes()),
        port,
        path: PATH.into(),
        method: "POST".into(),
        body: digest(body),
        issued_at: now,
        expires_at: now + 25,
    };
    let bytes = seal_connection(
        keys,
        PURPOSE,
        &serde_json::to_vec(&ticket).map_err(|_| Error::Corrupt)?,
    )
    .map_err(|_| Error::Corrupt)?;
    String::from_utf8(bytes).map_err(|_| Error::Corrupt)
}
pub(crate) fn router(
    operator: Operator,
    keys: Arc<MasterKeyRing>,
    origin: &str,
    port: u16,
) -> Router {
    let v2 = super::operator_auth::Verifier::new(keys.clone(), origin);
    Router::new()
        .route(PATH, post(handle))
        .route_layer(middleware::from_fn_with_state(
            PATH,
            super::operator_audit::record,
        ))
        .with_state(Control {
            operator,
            auth: Authorization {
                v2: v2.clone(),
                keys,
                deployment: digest(origin.as_bytes()),
                port,
            },
        })
        .merge(super::operator_challenge::router(v2, CHALLENGE_PATH, PATH))
}
impl Authorization {
    fn authorize(
        &self,
        peer: SocketAddr,
        headers: &HeaderMap,
        body: &[u8],
        now: i64,
    ) -> Option<u8> {
        if body.len() > 8192 {
            return None;
        }
        let raw = headers
            .get("authorization")?
            .to_str()
            .ok()?
            .strip_prefix("Bearer ")?;
        if let Some(kid) = self.v2.authorize(peer, raw, PATH, body, now) {
            return Some(kid);
        }
        if !peer.ip().is_loopback() {
            return None;
        }
        let opened = open_connection(&self.keys, PURPOSE, raw.as_bytes()).ok()?;
        let t: Ticket = serde_json::from_slice(&opened.payload).ok()?;
        (t.purpose == PURPOSE
            && t.deployment == self.deployment
            && t.port == self.port
            && t.path == PATH
            && t.method == "POST"
            && t.body == digest(body)
            && t.issued_at <= now
            && Some(t.expires_at) == t.issued_at.checked_add(25)
            && t.expires_at > now)
            .then_some(opened.kid)
    }
}

async fn handle(
    State(control): State<Control>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    respond(&control.auth, peer, headers, body, |command, key_id| {
        execute(&control.operator, command, key_id)
    })
    .await
}

async fn respond<F, Fut>(
    auth: &Authorization,
    peer: SocketAddr,
    headers: HeaderMap,
    body: Bytes,
    execute: F,
) -> Response
where
    F: FnOnce(Command, u8) -> Fut,
    Fut: std::future::Future<Output = Result<serde_json::Value, Failure>>,
{
    let mut audit = Metadata {
        action: Action::Unknown,
        key_id: None,
    };
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let Some(authority_key_id) = auth.authorize(peer, &headers, &body, now) else {
        return audit.response(StatusCode::UNAUTHORIZED);
    };
    audit.key_id = Some(authority_key_id);
    let Ok(command) = serde_json::from_slice::<Command>(&body) else {
        return audit.response(StatusCode::BAD_REQUEST);
    };
    audit.action = Action::parse(&command.action);
    if !matches!(
        (command.action.as_str(), &command.request, &command.audit),
        ("list", None, None) | ("dry_run" | "apply", Some(_), None) | ("audit", None, Some(_))
    ) {
        return audit.response(StatusCode::BAD_REQUEST);
    }
    let mutation = command.action == "apply";
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        execute(command, authority_key_id),
    )
    .await
    .unwrap_or(Err(Failure::from(Error::Unavailable)));
    audit.response(match result {
        Ok(value) => ([("cache-control", "no-store")], Json(value)).into_response(),
        Err(error) => (
            if error.storage() == Error::Unavailable {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::CONFLICT
            },
            Json(error.document(mutation)),
        )
            .into_response(),
    })
}

async fn execute(
    operator: &Operator,
    command: Command,
    authority_key_id: u8,
) -> Result<serde_json::Value, Failure> {
    match (command.action.as_str(), command.request, command.audit) {
        ("list", None, None) => serde_json::to_value(operator.inspect().await?)
            .map_err(|_| Failure::from(Error::Corrupt)),
        ("dry_run", Some(req), None) => serde_json::to_value(operator.preview(&req).await?)
            .map_err(|_| Failure::from(Error::Corrupt)),
        ("apply", Some(req), None) => {
            serde_json::to_value(operator.apply(&req, authority_key_id).await?)
                .map_err(|_| Failure::from(Error::Corrupt))
        }
        ("audit", None, Some(id)) => serde_json::to_value(operator.audit(&id).await?)
            .map_err(|_| Failure::from(Error::Corrupt)),
        _ => Err(Failure::from(Error::Corrupt)),
    }
}

#[cfg(test)]
#[path = "operator_http_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "operator_security_tests.rs"]
mod security_tests;
