use std::{
    collections::HashMap,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

use axum::{extract::Query, http::StatusCode, response::IntoResponse, routing::get, Router};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::producer_token::{ProducerToken, ProducerTokenError, ProducerTokenProvider};

use super::{
    super::standing_wire::{FundingState, Validation},
    *,
};

mod image_update;
pub(in crate::sandbox) use image_update::ImageUpdateStanding;
mod mongo_race;
mod producer_scope;
pub(in crate::sandbox::funding) mod reconciler;

#[tokio::test]
#[ignore = "requires the pinned external golden manifest"]
async fn c4_golden_client_cases() {
    let root = std::env::var_os("CMA_SANDBOX_GOLDEN_DIR").expect("golden fixture directory");
    let root = Path::new(&root);
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&sums)),
        "90baf58c689f57aa915b850100f1126fc615697ea07d94fa3d3bbc05bb454385"
    );
    for record in std::str::from_utf8(&sums).unwrap().lines() {
        let (hash, file) = record.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(file)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), hash, "{file}");
    }
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(root.join("CASES.json")).unwrap()).unwrap();
    let cases: Vec<_> = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| {
            case["id"].as_str().unwrap().starts_with("c4-")
                && case["consumers"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("cma_client"))
        })
        .collect();
    assert_eq!(cases.len(), 49, "C4 client inventory");
    for case in cases {
        run_case(root, case).await;
    }
    println!("C4 golden 49/49 cases");
}

async fn run_case(root: &Path, case: &Value) {
    let id = case["id"].as_str().unwrap();
    let mapping = &case["auth"]["owner_mapping"];
    let owner = OwnerRef {
        issuer: mapping["issuer"].as_str().unwrap().into(),
        subject: mapping["subject"].as_str().unwrap().into(),
        kind: serde_json::from_value(mapping["kind"].clone()).unwrap(),
    };
    let mut retained: Option<(Retained, Observation)> = None;
    let origin = "https://identity.example".parse().unwrap();
    let return_url = "https://cma.example/usage?billing_return=1"
        .parse()
        .unwrap();
    let start_clock: u64 = case["clock_ms"].as_str().unwrap().parse().unwrap();
    let start = Instant::now();
    for step in case["steps"].as_array().unwrap() {
        let clock = step["clock_ms"]
            .as_str()
            .map_or(start_clock, |clock| clock.parse().unwrap());
        let now = start + Duration::from_millis(clock.saturating_sub(start_clock));
        match step["kind"].as_str().unwrap() {
            "observe" => {
                let path = step["body_file"].as_str().unwrap();
                let bytes = std::fs::read(root.join(path)).unwrap();
                let response = Validation {
                    owner: &owner,
                    checkout_base: &origin,
                    return_url: &return_url,
                    minimum_revision: retained
                        .as_ref()
                        .map(|(record, _)| record.standing_revision),
                    wall_ms: clock,
                    monotonic: now,
                }
                .decode(&bytes)
                .and_then(|observation| {
                    if let Some((record, _)) = &retained {
                        record.accept(&observation)?;
                    }
                    Ok(observation)
                });
                match step["result"].as_str().unwrap() {
                    "accept" => {
                        let observation = response.unwrap_or_else(|error| panic!("{id}: {error}"));
                        retained = Some((Retained::new(&observation), observation));
                    }
                    "reject" => assert!(response.is_err(), "{id} accepted invalid standing"),
                    "ignore" => assert_eq!(
                        response.err(),
                        Some(StandingError::RevisionUnavailable),
                        "{id}"
                    ),
                    result => panic!("unsupported golden observation result: {result}"),
                }
            }
            "operation" => match step["operation"].as_str().unwrap() {
                "fail_authoritative_observation" => {
                    let failure = step["failure"].as_str().unwrap();
                    let observation = &retained.as_ref().unwrap().1;
                    assert!(
                        observation.expires > now,
                        "{id} should begin with a live lease"
                    );
                    if failure == "cached_response" {
                        assert!(
                            fixture_read("fresh_response", &observation.standing)
                                .await
                                .is_ok(),
                            "{id} control"
                        );
                    }
                    assert_eq!(
                        fixture_read(failure, &observation.standing).await.err(),
                        Some(StandingError::Unavailable),
                        "{id}"
                    );
                }
                "check_lease" => {
                    assert_eq!(step["expected_result"], "expired");
                    assert!(
                        retained.as_ref().unwrap().1.expires <= now,
                        "{id} extended a lease"
                    );
                }
                "recheck_after_return" => {
                    assert_eq!(step["expected_unlock"], false);
                    assert_eq!(
                        retained.as_ref().unwrap().1.standing.funding_state,
                        FundingState::Restricted
                    );
                }
                operation => panic!("unsupported C4 golden operation: {operation}"),
            },
            kind => panic!("unsupported C4 golden step: {kind}"),
        }
        assert_retained(
            id,
            retained.as_ref().map(|(_, observation)| observation),
            &step["retained_authority"],
        );
    }
}

fn assert_retained(case: &str, retained: Option<&Observation>, expected: &Value) {
    if expected.is_null() {
        return;
    }
    let decision = serde_json::to_value(&retained.unwrap().standing).unwrap();
    if expected.is_string() {
        assert_eq!(&decision["standing_revision"], expected, "{case}");
    } else {
        for (field, value) in expected.as_object().unwrap() {
            assert_eq!(&decision[field], value, "{case} retained {field}");
        }
    }
}

struct SyntheticProducer(AtomicUsize);

#[async_trait::async_trait]
impl ProducerTokenProvider for SyntheticProducer {
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {
        Ok(ProducerToken::new("synthetic-producer".into()))
    }

    async fn rejected(
        &self,
        _: &ProducerToken,
    ) -> Result<Option<ProducerToken>, ProducerTokenError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Some(ProducerToken::new(
            "synthetic-refreshed-producer".into(),
        )))
    }
}

struct DelayedRefresh {
    delegate: Arc<SyntheticProducer>,
    delay: Duration,
}

#[async_trait::async_trait]
impl ProducerTokenProvider for DelayedRefresh {
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {
        self.delegate.token().await
    }

    async fn rejected(
        &self,
        previous: &ProducerToken,
    ) -> Result<Option<ProducerToken>, ProducerTokenError> {
        let refreshed = self.delegate.rejected(previous).await?;
        tokio::time::sleep(self.delay).await;
        Ok(refreshed)
    }
}

async fn fixture_read(failure: &str, standing: &Standing) -> Result<Observation, StandingError> {
    fixture_read_with_refresh_delay(failure, standing, Duration::ZERO).await
}

async fn fixture_read_with_refresh_delay(
    failure: &str,
    standing: &Standing,
    refresh_delay: Duration,
) -> Result<Observation, StandingError> {
    let owner = &standing.owner_ref;
    let mut current = standing.clone();
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    current.observed_at_ms = Decimal(now);
    current.valid_until_ms = Decimal(now + 120_000);
    let failure = failure.to_owned();
    let expect_refresh = matches!(
        failure.as_str(),
        "401_and_token_refresh"
            | "refresh_success"
            | "aggregate_timeout"
            | "delayed_retry_response"
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let request_count = requests.clone();
    let redirect_count = requests.clone();
    let redirected = current.clone();
    let expected = owner.clone();
    let app = Router::new()
        .route(
            "/account-standing",
            get(
                move |Query(query): Query<HashMap<String, String>>| async move {
                    assert_eq!(query.len(), 4);
                    assert_eq!(query["owner_issuer"], expected.issuer);
                    assert_eq!(query["owner_subject"], expected.subject);
                    assert_eq!(query["owner_kind"], expected.kind.as_str());
                    assert_eq!(query["min_standing_revision"], "42");
                    let attempt = request_count.fetch_add(1, Ordering::SeqCst);
                    if failure == "aggregate_timeout" {
                        tokio::time::sleep(Duration::from_millis(1_200)).await;
                        if attempt == 0 {
                            return StatusCode::UNAUTHORIZED.into_response();
                        }
                    }
                    if matches!(
                        failure.as_str(),
                        "refresh_success" | "delayed_retry_response"
                    ) && attempt == 0
                    {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    if failure == "delayed_retry_response" {
                        tokio::time::sleep(Duration::from_millis(1_200)).await;
                    }
                    match failure.as_str() {
                        "timeout" => {
                            tokio::time::sleep(Duration::from_secs(3)).await;
                            StatusCode::SERVICE_UNAVAILABLE.into_response()
                        }
                        "401_and_token_refresh" => StatusCode::UNAUTHORIZED.into_response(),
                        "304" => StatusCode::NOT_MODIFIED.into_response(),
                        "fresh_response"
                        | "refresh_success"
                        | "aggregate_timeout"
                        | "delayed_retry_response" => {
                            ([("cache-control", "no-store")], axum::Json(current)).into_response()
                        }
                        "cached_response" => (
                            [("age", "1"), ("cache-control", "no-store")],
                            axum::Json(current),
                        )
                            .into_response(),
                        "etag" => (
                            [("etag", "\"synthetic\""), ("cache-control", "no-store")],
                            axum::Json(current),
                        )
                            .into_response(),
                        "cacheable" => (
                            [("cache-control", "private, max-age=30")],
                            axum::Json(current),
                        )
                            .into_response(),
                        "wrong_media" => (
                            [("cache-control", "no-store")],
                            serde_json::to_string(&current).unwrap(),
                        )
                            .into_response(),
                        "wrong_status" => (
                            StatusCode::CREATED,
                            [("cache-control", "no-store")],
                            axum::Json(current),
                        )
                            .into_response(),
                        "oversize" => {
                            let mut body = serde_json::to_string(&current).unwrap();
                            body.push_str(&" ".repeat(32 * 1024));
                            (
                                [
                                    ("cache-control", "no-store"),
                                    ("content-type", "application/json"),
                                ],
                                body,
                            )
                                .into_response()
                        }
                        "redirect" => (
                            StatusCode::TEMPORARY_REDIRECT,
                            [("location", "/redirect-target")],
                        )
                            .into_response(),
                        other => panic!("unsupported outage: {other}"),
                    }
                },
            ),
        )
        .route(
            "/redirect-target",
            get(move || async move {
                redirect_count.fetch_add(1, Ordering::SeqCst);
                ([("cache-control", "no-store")], axum::Json(redirected))
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let producer = Arc::new(SyntheticProducer(AtomicUsize::new(0)));
    let refresh_producer: Arc<dyn ProducerTokenProvider> = if refresh_delay.is_zero() {
        producer.clone()
    } else {
        Arc::new(DelayedRefresh {
            delegate: producer.clone(),
            delay: refresh_delay,
        })
    };
    let client = StandingClient::with_producer(
        SandboxFinancialConfig {
            producer: crate::config::SandboxBillingConfig {
                base_url: base,
                credential_ref: String::new(),
                client_credentials: None,
                producer_id: "synthetic-producer".into(),
            },
            issuer: owner.issuer.clone(),
            checkout_base: "https://identity.example".parse().unwrap(),
            return_url: "https://cma.example/usage?billing_return=1"
                .parse()
                .unwrap(),
            enforce: false,
        },
        refresh_producer,
    )
    .unwrap();
    let result = client.read(owner, Some(Decimal(42))).await;
    server.abort();
    assert_eq!(
        producer.0.load(Ordering::SeqCst),
        usize::from(expect_refresh)
    );
    assert_eq!(
        requests.load(Ordering::SeqCst),
        1 + usize::from(expect_refresh)
    );
    result
}

#[tokio::test]
async fn c4_transport_requires_fresh_bounded_json_and_retries_one_unauthorized_read() {
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: "synthetic-owner".into(),
        kind: OwnerKind::User,
    };
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    let body = reconciler::standing(&owner, now, now + 120_000);
    for control in ["fresh_response", "refresh_success"] {
        assert!(fixture_read(control, &body).await.is_ok(), "{control}");
    }
    for failure in [
        "cached_response",
        "etag",
        "cacheable",
        "wrong_media",
        "wrong_status",
        "redirect",
        "401_and_token_refresh",
    ] {
        assert_eq!(
            fixture_read(failure, &body).await.err(),
            Some(StandingError::Unavailable),
            "{failure}"
        );
    }
    assert_eq!(
        fixture_read("oversize", &body).await.err(),
        Some(StandingError::Invalid)
    );
}

#[tokio::test]
async fn c4_unauthorized_retry_shares_the_original_read_deadline() {
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: "synthetic-budget-owner".into(),
        kind: OwnerKind::User,
    };
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    let body = reconciler::standing(&owner, now, now + 120_000);
    assert_eq!(
        fixture_read("aggregate_timeout", &body).await.err(),
        Some(StandingError::Unavailable)
    );
}

#[tokio::test]
async fn c4_producer_refresh_and_retry_response_share_the_original_read_deadline() {
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: "synthetic-refresh-budget-owner".into(),
        kind: OwnerKind::User,
    };
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    let body = reconciler::standing(&owner, now, now + 120_000);
    let control = fixture_read("delayed_retry_response", &body).await.unwrap();
    assert_eq!(control.standing.owner_ref, owner);
    assert_eq!(control.standing.standing_revision, body.standing_revision);
    assert_eq!(
        fixture_read_with_refresh_delay(
            "delayed_retry_response",
            &body,
            Duration::from_millis(1_200),
        )
        .await
        .err(),
        Some(StandingError::Unavailable)
    );
}
