use super::*;
use crate::{
    auth::persistence::SecretValue,
    store::outbox_debts::{AttemptError, UnbindTarget},
};
use axum::{
    extract::{Request, State},
    http::{header, Method, StatusCode},
    response::{IntoResponse, Response},
    Router,
};
use layer2_core::{resource_access::ResourceOwner, CompensationDebtKind, DeterministicKeyTree};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
use unbind::{ConnectionCustody, QualifiedUnbind, UnbindAuthority, UnbindFailure};

const OWNER: &str = "fixture-organization";
const GRANT: &str = "synthetic-owner-grant";
const CHANNEL: &str = "/v1/channels/channel%2Ffixture?expected_version=17";
const REQUALIFIED_CHANNEL: &str = "/v1/channels/channel%2Ffixture?expected_version=18";
const CONNECTION: &str = "/v1/channel-connections/connection%2Ffixture";

fn fixture_target() -> UnbindTarget {
    UnbindTarget {
        channel_id: "channel/fixture".into(),
        connection_ref: "connection/fixture".into(),
        binding_id: "binding-fixture".into(),
        version: 17,
    }
}

#[derive(Clone, Copy)]
enum Reply {
    Gateway(u16),
    Problem(u16, &'static str),
    ProxyError(u16, Option<&'static str>),
    WrongProtocol,
    ProxyAbsence,
    Withheld,
}

#[derive(Debug)]
struct Call {
    uri: String,
    owner: String,
}

struct PeerState {
    replies: Mutex<VecDeque<Reply>>,
    calls: Mutex<Vec<Call>>,
}

struct Peer {
    state: Arc<PeerState>,
    gateway: client::GatewayClient,
    connections: connections::ChannelConnections,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Peer {
    async fn start(replies: impl IntoIterator<Item = Reply>) -> Self {
        let state = Arc::new(PeerState {
            replies: Mutex::new(replies.into_iter().collect()),
            calls: Mutex::new(Vec::new()),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().fallback(delete).with_state(state.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .unwrap();
        let gateway = client::GatewayClient::new(
            http.clone(),
            GatewayConfig {
                binding_preparation_enabled: false,
                conversation_reset_enabled: false,
                base_url: base.clone(),
                public_url: base.clone(),
                public_api_url: base.clone(),
                public_api_aliases: vec![],
            }
            .endpoints(),
            "https://identity.invalid".into(),
        )
        .unwrap();
        let connections = connections::ChannelConnections::new(http, &base, &base).unwrap();
        Self {
            state,
            gateway,
            connections,
            server,
        }
    }

    async fn unbind(
        &self,
        owner: &str,
        connection: ConnectionCustody,
    ) -> Result<String, UnbindFailure> {
        self.unbind_requalified(owner, connection, None).await
    }

    async fn unbind_requalified(
        &self,
        owner: &str,
        connection: ConnectionCustody,
        requalified: Option<&UnbindTarget>,
    ) -> Result<String, UnbindFailure> {
        let resource_owner = ResourceOwner::Organization {
            subject: SubjectId::new(owner),
        };
        let key = DeterministicKeyTree::new("sandbox", "retire", 7).compensation_effect_key(
            CompensationDebtKind::ChannelUnbind,
            "unbind",
            "binding-fixture",
        );
        let target = fixture_target();
        unbind::unbind_targets(
            &self.gateway,
            &self.connections,
            UnbindAuthority {
                debt_owner: &SubjectId::new(OWNER),
                resource_owner: &resource_owner,
                grant: &SecretValue::new(GRANT.into()),
                qualified_targets: &[QualifiedUnbind {
                    target: &target,
                    connection,
                    requalified,
                }],
            },
            std::slice::from_ref(&target),
            &key,
            &|| true,
        )
        .await
    }

    fn assert_calls(&self, expected: &[&str]) {
        let calls = self.state.calls.lock().unwrap();
        assert_eq!(
            calls
                .iter()
                .map(|call| call.uri.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(calls.iter().all(|call| call.owner == OWNER));
    }
}

async fn delete(State(state): State<Arc<PeerState>>, request: Request) -> Response {
    assert_eq!(request.method(), Method::DELETE);
    assert_eq!(
        request.headers()[header::AUTHORIZATION],
        format!("Bearer {GRANT}")
    );
    state.calls.lock().unwrap().push(Call {
        uri: request.uri().to_string(),
        owner: request.headers()["x-cmaeg-owner"].to_str().unwrap().into(),
    });
    let reply = state
        .replies
        .lock()
        .unwrap()
        .pop_front()
        .expect("one reply per admitted delete");
    match reply {
        Reply::Gateway(404) => (
            StatusCode::NOT_FOUND,
            [
                ("cmaeg-protocol-version", "1"),
                ("content-type", "application/problem+json"),
            ],
            r#"{"status":404,"code":"channel_not_found"}"#,
        )
            .into_response(),
        Reply::Gateway(status) => (
            StatusCode::from_u16(status).unwrap(),
            [("cmaeg-protocol-version", "1")],
        )
            .into_response(),
        Reply::Problem(status, code) => (
            StatusCode::from_u16(status).unwrap(),
            [
                ("cmaeg-protocol-version", "1"),
                ("content-type", "application/problem+json"),
            ],
            json!({"status": status, "code": code}).to_string(),
        )
            .into_response(),
        Reply::ProxyError(status, protocol) => {
            let mut reply = StatusCode::from_u16(status).unwrap().into_response();
            if let Some(protocol) = protocol {
                reply.headers_mut().insert(
                    "cmaeg-protocol-version",
                    axum::http::HeaderValue::from_static(protocol),
                );
            }
            reply
        }
        Reply::WrongProtocol => {
            (StatusCode::NO_CONTENT, [("cmaeg-protocol-version", "2")]).into_response()
        }
        Reply::ProxyAbsence => {
            (StatusCode::NOT_FOUND, [("cmaeg-protocol-version", "1")]).into_response()
        }
        Reply::Withheld => std::future::pending().await,
    }
}

#[tokio::test]
async fn d3_outbox_channel_and_connection_delete_accept_200_204_404() {
    let mut evidence = Vec::new();
    for status in [200, 204, 404] {
        let peer = Peer::start([Reply::Gateway(status); 2]).await;
        evidence.push(
            peer.unbind(OWNER, ConnectionCustody::Exclusive)
                .await
                .unwrap(),
        );
        peer.assert_calls(&[CHANNEL, CONNECTION]);
    }
    assert!(evidence.windows(2).all(|pair| pair[0] == pair[1]));
}

#[tokio::test]
async fn d3_outbox_repeat_after_lost_response_reuses_same_target_and_version() {
    let peer = Peer::start([Reply::Withheld, Reply::Gateway(404), Reply::Gateway(204)]).await;
    assert_eq!(
        peer.unbind(OWNER, ConnectionCustody::Exclusive).await,
        Err(UnbindFailure::Retry(AttemptError::Unavailable))
    );
    peer.unbind(OWNER, ConnectionCustody::Exclusive)
        .await
        .unwrap();
    peer.assert_calls(&[CHANNEL, CHANNEL, CONNECTION]);
}

#[tokio::test]
async fn d3_outbox_202_conflict_and_wrong_owner_cannot_settle() {
    for (reply, failure) in [
        (
            Reply::Gateway(202),
            UnbindFailure::Retry(AttemptError::ProofUnavailable),
        ),
        (
            Reply::Problem(409, "conflict"),
            UnbindFailure::VersionConflict,
        ),
        (
            Reply::Problem(409, "provider_rejected"),
            UnbindFailure::Permanent(AttemptError::AuthorityMismatch),
        ),
        (
            Reply::Problem(409, "unknown"),
            UnbindFailure::Retry(AttemptError::ProofUnavailable),
        ),
        (
            Reply::Gateway(409),
            UnbindFailure::Retry(AttemptError::ProofUnavailable),
        ),
        (
            Reply::Gateway(403),
            UnbindFailure::Permanent(AttemptError::AuthorityMismatch),
        ),
        (
            Reply::Gateway(429),
            UnbindFailure::Retry(AttemptError::Unavailable),
        ),
        (
            Reply::ProxyAbsence,
            UnbindFailure::Retry(AttemptError::ProofUnavailable),
        ),
    ] {
        let peer = Peer::start([reply]).await;
        assert_eq!(
            peer.unbind(OWNER, ConnectionCustody::Exclusive).await,
            Err(failure)
        );
        peer.assert_calls(&[CHANNEL]);
    }
    let peer = Peer::start([]).await;
    assert_eq!(
        peer.unbind("foreign-organization", ConnectionCustody::Exclusive)
            .await,
        Err(UnbindFailure::Permanent(AttemptError::AuthorityMismatch))
    );
    peer.assert_calls(&[]);
}

#[tokio::test]
async fn d3_outbox_requalifies_only_the_original_binding() {
    let peer = Peer::start([
        Reply::Problem(409, "conflict"),
        Reply::Gateway(204),
        Reply::Gateway(204),
    ])
    .await;
    assert_eq!(
        peer.unbind(OWNER, ConnectionCustody::Exclusive).await,
        Err(UnbindFailure::VersionConflict),
    );
    let mut current = fixture_target();
    current.version = 18;
    let mut replacement = current.clone();
    replacement.binding_id = "replacement-binding".into();
    assert_eq!(
        peer.unbind_requalified(OWNER, ConnectionCustody::Exclusive, Some(&replacement))
            .await,
        Err(UnbindFailure::Permanent(AttemptError::AuthorityMismatch)),
    );
    peer.unbind_requalified(OWNER, ConnectionCustody::Exclusive, Some(&current))
        .await
        .unwrap();
    peer.assert_calls(&[CHANNEL, REQUALIFIED_CHANNEL, CONNECTION]);
}

#[tokio::test]
async fn d3_outbox_does_not_cancel_a_shared_connection() {
    let peer = Peer::start([Reply::Gateway(204)]).await;
    assert!(peer.unbind(OWNER, ConnectionCustody::Shared).await.is_ok());
    peer.assert_calls(&[CHANNEL]);
}

#[tokio::test]
async fn d3_outbox_bot_deadline_and_gateway_protocol_stay_enforced() {
    let peer = Peer::start([Reply::WrongProtocol]).await;
    assert_eq!(
        peer.unbind(OWNER, ConnectionCustody::Exclusive).await,
        Err(UnbindFailure::Retry(AttemptError::Unavailable))
    );
    peer.assert_calls(&[CHANNEL]);

    let mut bot = super::effect_deadline::reserved_bot().await;
    bot.work.as_mut().unwrap().effect.as_mut().unwrap().deadline =
        layer2_core::rfc3339_at(std::time::SystemTime::UNIX_EPOCH);
    let dispatched = AtomicBool::new(false);
    let refused = bounded_effect(&bot, async {
        dispatched.store(true, Ordering::SeqCst);
        Ok(())
    })
    .await;
    assert_eq!(refused, Err(BotError::Conflict));
    assert!(!dispatched.load(Ordering::SeqCst));
}

#[tokio::test]
async fn d3_outbox_connection_refusals_require_gateway_protocol() {
    for (reply, failure) in [
        (
            Reply::ProxyError(403, None),
            UnbindFailure::Retry(AttemptError::ProofUnavailable),
        ),
        (
            Reply::ProxyError(409, Some("2")),
            UnbindFailure::Retry(AttemptError::ProofUnavailable),
        ),
        (
            Reply::Gateway(403),
            UnbindFailure::Permanent(AttemptError::AuthorityMismatch),
        ),
        (
            Reply::Gateway(409),
            UnbindFailure::Permanent(AttemptError::AuthorityMismatch),
        ),
    ] {
        let peer = Peer::start([Reply::Gateway(204), reply]).await;
        assert_eq!(
            peer.unbind(OWNER, ConnectionCustody::Exclusive).await,
            Err(failure)
        );
        peer.assert_calls(&[CHANNEL, CONNECTION]);
    }
}
