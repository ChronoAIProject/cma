#![cfg(feature = "nyxid-standing")]

use cma_usage::credit_standing::{
    exhaustion_notice, may_start, observe_answer, observe_hint, pause_episode, CreditStanding,
    CreditState, NyxIdStandingClient, StandingRead, StandingUpdate, StartDecision,
};
use reqwest::Url;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const OWNER: &str = "00000000-0000-4000-8000-000000000002";
const SERVICE: &str = "00000000-0000-4000-8000-000000000001";
const ISSUER: &str = "https://identity.example";
const OUTSIDE: &str = include_str!("fixtures/nyxid_standing/outside-rollout.json");
const LEFT: &str = include_str!("fixtures/nyxid_standing/left-rollout.json");
const NORMAL: &str = include_str!("fixtures/nyxid_standing/normal.json");
const LOW: &str = include_str!("fixtures/nyxid_standing/normal-low.json");
const EXHAUSTED: &str = include_str!("fixtures/nyxid_standing/restricted-credits-exhausted.json");
const HOLD: &str = include_str!("fixtures/nyxid_standing/restricted-wallet-on-hold.json");
const NOW: u64 = 1_796_880_006_000;

#[tokio::test]
async fn nyxid_standing_bodies_drive_admission_pause_and_notice_by_exact_episode() {
    use CreditState::{Normal, NotBilled, Restricted};

    let cases = [
        (OUTSIDE, NotBilled, 0, None, false, false),
        (NORMAL, Normal, 1, None, false, false),
        (LOW, Normal, 2, None, true, false),
        (EXHAUSTED, Restricted, 3, Some(3), true, true),
        (HOLD, Restricted, 4, Some(3), false, false),
        (LEFT, NotBilled, 5, None, false, false),
    ];
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!(
        "http://{}/api/v1/billing/sandboxes/",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let server = tokio::spawn(async move {
        for (body, ..) in cases {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
                assert!(request.len() < 4096);
            }
            let request = std::str::from_utf8(&request).unwrap();
            assert!(request.starts_with(&format!(
                "GET /api/v1/billing/sandboxes/standing/{OWNER} HTTP/1.1\r\n"
            )));
            assert!(request.contains("\r\nauthorization: Bearer fixture-token\r\n"));
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len(),
            );
            stream.write_all(headers.as_bytes()).await.unwrap();
            stream.write_all(body.as_bytes()).await.unwrap();
        }
    });
    let client = NyxIdStandingClient::new(&base, ISSUER.into(), SERVICE.into()).unwrap();
    let mut retained = CreditStanding::default();
    let mut zero_answer = None;
    for (_, state, revision, episode, low, exhausted) in cases {
        let evidence = client.read("fixture-token", OWNER).await.unwrap().evidence;
        assert_eq!(
            (
                evidence.state,
                evidence.revision,
                evidence.restricted_since_revision,
                evidence.low,
                evidence.exhausted_credit
            ),
            (state, revision, episode, low, exhausted),
        );
        if revision == 0 {
            zero_answer = Some(evidence);
            let newer_hint = observe_hint(CreditStanding::default(), 1);
            assert_eq!(
                observe_answer(newer_hint, evidence, NOW),
                StandingUpdate::Invalid
            );
        }
        let accepted = observe_answer(retained, evidence, NOW);
        let StandingUpdate::Stored(standing) = accepted else {
            panic!("revision {revision} was not stored: {accepted:?}");
        };
        assert_eq!(standing.highest_revision, revision);
        assert_eq!(standing.last, Some(evidence));
        let read = StandingRead::Refreshed(standing);
        let expected = if state == Restricted {
            StartDecision::Refuse
        } else {
            StartDecision::Allow
        };
        assert_eq!(may_start(true, read, NOW, false), expected);
        assert_eq!(may_start(true, read, NOW, true), expected);
        assert_eq!(pause_episode(true, read, NOW), episode);
        assert_eq!(
            exhaustion_notice(accepted, None, None, NOW),
            if exhausted { episode } else { None }
        );
        retained = standing;
    }
    assert_eq!(
        observe_answer(retained, zero_answer.unwrap(), NOW),
        StandingUpdate::Invalid,
    );
    server.await.unwrap();
}
