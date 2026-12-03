use super::*;
use axum::{body::Body, http::Request as HttpRequest};
use base64::{engine::general_purpose::STANDARD, Engine};
use tower::ServiceExt;

const ORIGIN: &str = "https://operator-fixture.invalid";

fn authorization() -> Authorization {
    use ring::rand::SecureRandom;
    let mut key = [0; 32];
    ring::rand::SystemRandom::new().fill(&mut key).unwrap();
    let keys = Arc::new(MasterKeyRing::parse(&format!("3:{}", STANDARD.encode(key))).unwrap());
    Authorization {
        v2: super::super::operator_auth::Verifier::new(keys.clone(), ORIGIN),
        keys,
        deployment: digest(ORIGIN.as_bytes()),
        port: 8090,
    }
}

// Exercise the production authorization boundary independently of Mongo-backed execution.
async fn probe(
    State(auth): State<Authorization>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    match auth.authorize(peer, &headers, &body, now) {
        Some(3) => StatusCode::OK,
        Some(_) => panic!("wrong authority key ID"),
        None => StatusCode::UNAUTHORIZED,
    }
}

async fn send(router: &Router, peer: &str, token: Option<&str>, body: &[u8]) -> StatusCode {
    let mut request =
        HttpRequest::post(PATH).extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    router
        .clone()
        .oneshot(request.body(Body::from(body.to_vec())).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn http_authorization_accepts_each_v2_command_and_rejects_tampering_replay_and_public_peers()
{
    let auth = authorization();
    let router = Router::new()
        .route(PATH, post(probe))
        .with_state(auth.clone());
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    for action in ["list", "dry_run", "apply", "audit"] {
        let command = Command {
            action: action.into(),
            request: matches!(action, "dry_run" | "apply").then(|| Request {
                binding: super::super::unresolved::Binding {
                    partition: "synthetic".into(),
                    head_work: "work".into(),
                    head_version: 1,
                },
                request_id: uuid::Uuid::new_v4().to_string(),
                reason: "fixture".into(),
                plan_digest: Some("digest".into()),
            }),
            audit: (action == "audit").then(|| uuid::Uuid::new_v4().to_string()),
        };
        let body = serde_json::to_vec(&command).unwrap();
        for peer in ["127.0.0.1:42000", "10.1.2.3:42000", "[fd00::2]:42000"] {
            let raw = challenge_request(&auth.keys, ORIGIN, PATH, now).unwrap();
            let (challenge, _) = auth
                .v2
                .issue_challenge(peer.parse().unwrap(), &raw, PATH, now)
                .unwrap();
            let token = ticket_v2(&auth.keys, ORIGIN, PATH, &body, now, &challenge).unwrap();
            assert_eq!(
                send(&router, peer, None, &body).await,
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                send(&router, peer, Some(&token), b"tampered").await,
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                send(&router, "192.0.2.1:42000", Some(&token), &body).await,
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                send(&router, peer, Some(&token), &body).await,
                StatusCode::OK
            );
            assert_eq!(
                send(&router, peer, Some(&token), &body).await,
                StatusCode::UNAUTHORIZED
            );
        }
        for (origin, issued) in [
            (ORIGIN, now - 26),
            (ORIGIN, now + 60),
            ("https://wrong.invalid", now),
        ] {
            let raw = challenge_request(&auth.keys, ORIGIN, PATH, now).unwrap();
            let (challenge, _) = auth
                .v2
                .issue_challenge("10.1.2.3:42000".parse().unwrap(), &raw, PATH, now)
                .unwrap();
            let token = ticket_v2(&auth.keys, origin, PATH, &body, issued, &challenge).unwrap();
            assert_eq!(
                send(&router, "10.1.2.3:42000", Some(&token), &body).await,
                StatusCode::UNAUTHORIZED
            );
        }
    }
}

#[tokio::test]
async fn legacy_operator_tickets_keep_loopback_retries_port_and_body_binding() {
    let auth = authorization();
    let router = Router::new()
        .route(PATH, post(probe))
        .with_state(auth.clone());
    let body = br#"{"action":"list","request":null,"audit":null}"#;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let token = ticket(&auth.keys, ORIGIN, 8090, body, now).unwrap();
    for peer in ["127.0.0.1:42000", "[::1]:42000"] {
        for _ in 0..2 {
            assert_eq!(
                send(&router, peer, Some(&token), body).await,
                StatusCode::OK
            );
        }
    }
    for peer in [
        "10.1.2.3:42000",
        "100.64.0.1:42000",
        "[fd00::2]:42000",
        "192.0.2.1:42000",
    ] {
        assert_eq!(
            send(&router, peer, Some(&token), body).await,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        send(&router, "127.0.0.1:42000", Some(&token), b"changed").await,
        StatusCode::UNAUTHORIZED
    );
    for (origin, port, issued) in [
        (ORIGIN, 8091, now),
        ("https://other.invalid", 8090, now),
        (ORIGIN, 8090, now - 25),
    ] {
        let token = ticket(&auth.keys, origin, port, body, issued).unwrap();
        assert_eq!(
            send(&router, "127.0.0.1:42000", Some(&token), body).await,
            StatusCode::UNAUTHORIZED
        );
    }
}
