use super::*;
use crate::http::readiness::Readiness;
use base64::{engine::general_purpose::STANDARD, Engine};

fn setup() -> (Control, Readiness) {
    use ring::rand::SecureRandom;
    let mut material = [0u8; 32];
    ring::rand::SystemRandom::new().fill(&mut material).unwrap();
    let keys = Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode(material))).unwrap());
    let readiness = Readiness::initialized();
    let control = Control::new(
        keys,
        TurnTracker::new(readiness.clone()),
        8090,
        "https://fixture.invalid",
    );
    (control, readiness)
}

#[test]
fn drain_auth_binds_loopback_deployment_port_and_bounded_time() {
    let (control, _) = setup();
    let token = ticket(&control.keys, 8090, "https://fixture.invalid", 1000).unwrap();
    let peer = "127.0.0.1:42000".parse().unwrap();
    assert_eq!(control.authorize(peer, &token, 1000), Some(1));
    assert_eq!(control.authorize(peer, &token, 1024), Some(1));
    assert!(control.authorize(peer, &token, 999).is_none());
    assert!(control.authorize(peer, &token, 1025).is_none());
    assert!(control
        .authorize("192.0.2.1:42000".parse().unwrap(), &token, 1000)
        .is_none());
    for (port, origin) in [
        (8091, "https://fixture.invalid"),
        (8090, "https://other.invalid"),
    ] {
        let wrong = ticket(&control.keys, port, origin, 1000).unwrap();
        assert!(control.authorize(peer, &wrong, 1000).is_none());
    }
    let (other, _) = setup();
    assert!(other.authorize(peer, &token, 1000).is_none());
    assert!(control.authorize(peer, "malformed", 1000).is_none());
}

#[tokio::test]
async fn drain_is_idempotent_and_readiness_never_returns() {
    let (control, readiness) = setup();
    assert!(readiness.report().ready);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(10), control.requested())
            .await
            .is_err()
    );
    control.start();
    control.requested().await;
    control.start();
    control.requested().await;
    assert!(!readiness.report().ready);
    assert!(control.tracker.is_draining());
}

#[tokio::test]
async fn http_drain_refuses_bad_auth_and_payload_then_accepts_retries() {
    let (control, readiness) = setup();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            control
                .router(true)
                .into_make_service_with_connect_info::<SocketAddr>(),
        )
        .into_future(),
    );
    let client = reqwest::Client::new();
    let url = format!("http://{address}{PATH}");
    assert_eq!(client.post(&url).send().await.unwrap().status(), 401);
    assert!(readiness.report().ready);
    let token = ticket(
        &control.keys,
        8090,
        "https://fixture.invalid",
        time::OffsetDateTime::now_utc().unix_timestamp(),
    )
    .unwrap();
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(&token)
            .body("unexpected")
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert!(readiness.report().ready);
    for _ in 0..2 {
        assert_eq!(
            client
                .post(&url)
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .status(),
            204
        );
        assert!(!readiness.report().ready);
    }
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
}

use std::future::IntoFuture;

#[tokio::test]
async fn v2_drain_binds_private_peer_body_path_and_nonce_before_readiness_changes() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    let (control, readiness) = setup();
    let router = control.router(true);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let v2 = |origin, path, body, issued| {
        let raw = super::super::operator_auth::challenge_request(
            &control.keys,
            "https://fixture.invalid",
            PATH,
            now,
        )
        .unwrap();
        let (challenge, _) = control
            .v2
            .issue_challenge("10.1.2.3:42000".parse().unwrap(), &raw, PATH, now)
            .unwrap();
        super::super::operator_auth::ticket(&control.keys, origin, path, body, issued, &challenge)
            .unwrap()
    };
    let token = v2("https://fixture.invalid", PATH, b"", now);
    let send = |peer: &str, token: Option<String>, body: &'static str| {
        let mut request =
            Request::post(PATH).extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        router
            .clone()
            .oneshot(request.body(Body::from(body)).unwrap())
    };
    for (peer, token, body) in [
        ("10.1.2.3:42000", None, ""),
        ("10.1.2.3:42000", Some(token.clone()), "tampered"),
        ("192.0.2.1:42000", Some(token.clone()), ""),
        (
            "10.1.2.3:42000",
            Some(v2("https://other.invalid", PATH, b"", now)),
            "",
        ),
        (
            "10.1.2.3:42000",
            Some(v2("https://fixture.invalid", PATH, b"", now - 26)),
            "",
        ),
        (
            "10.1.2.3:42000",
            Some(v2(
                "https://fixture.invalid",
                super::super::operator_http::PATH,
                b"",
                now,
            )),
            "",
        ),
        (
            "10.1.2.3:42000",
            Some(ticket(&control.keys, 8090, "https://fixture.invalid", now).unwrap()),
            "",
        ),
    ] {
        assert_eq!(
            send(peer, token, body).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        assert!(readiness.report().ready);
    }
    assert_eq!(
        send("10.1.2.3:42000", Some(token.clone()), "")
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    assert!(!readiness.report().ready);
    assert_eq!(
        send("10.1.2.3:42000", Some(token), "")
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    for peer in ["127.0.0.1:42000", "[fd00::2]:42000"] {
        let token = v2("https://fixture.invalid", PATH, b"", now);
        assert_eq!(
            send(peer, Some(token), "").await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
    }
}
