//! Operator writes answer with the idempotency ledger's state.
use super::*;
use crate::rest::admin::warm_pools::*;
use layer2_core::Caller;

/// Answers each write by its `Idempotency-Key`, standing in for a ledger.
struct Ledger;

fn view() -> WarmPoolView {
    WarmPoolView {
        prepared_slots: 0,
        id: "wp_v2".into(),
        revision: 2,
        config_sha256: "e".repeat(64),
        image: "image@sha256:released".into(),
        cpu_millis: 1000,
        memory_mib: 1024,
        target_replicas: 1,
        provider_target_replicas: Some(1),
        ready_replicas: Some(1),
        observed: true,
        status: "ready".into(),
        retirement_status: None,
        resource_name: Some("cma-pool-v2".into()),
        error: None,
        reconciliation_failure: None,
        machine: false,
        current_runtime: Some(true),
    }
}

fn answer(
    key: Option<&str>,
    matches_settled: bool,
) -> Result<AdminPoolWriteOutcome, AdminWriteError> {
    match key {
        Some("settled") if matches_settled => Ok(AdminPoolWriteOutcome::settled(view())),
        Some("settled") => Err(AdminWriteError::IdempotencyKeyReused),
        Some("reused") => Err(AdminWriteError::IdempotencyKeyReused),
        Some("retired") => Err(AdminWriteError::Gone),
        Some("draining") => Err(AdminWriteError::Pool(WarmPoolError::Conflict)),
        _ => Ok(AdminPoolWriteOutcome::accepted(view())),
    }
}

#[async_trait]
impl WarmPoolAdministration for Ledger {
    async fn list(&self, _: &Caller) -> Result<WarmPoolList, WarmPoolError> {
        Err(WarmPoolError::Unavailable)
    }
    async fn configure_outcome(
        &self,
        _: &Caller,
        key: &str,
        body: ConfigureWarmPoolBody,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError> {
        answer(
            Some(key),
            body.target_replicas == 1 && body.cpu_millis == 1000 && body.memory_mib == 1024,
        )
    }
    async fn resize_outcome(
        &self,
        _: &Caller,
        key: Option<&str>,
        _: &str,
        body: ResizeWarmPoolBody,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError> {
        answer(
            key,
            body.expected_revision == 2 && body.target_replicas == 1,
        )
    }
    async fn reconcile_outcome(
        &self,
        _: &Caller,
        key: Option<&str>,
        _: &str,
        body: ReconcileWarmPoolBody,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError> {
        answer(key, body.expected_revision == 2)
    }
}

fn writes() -> [(Method, &'static str, Value); 3] {
    [
        (
            Method::POST,
            "/api/v1/admin/warm-pools",
            json!({"cpu_millis":1000,"memory_mib":1024,"target_replicas":1}),
        ),
        (
            Method::PUT,
            "/api/v1/admin/warm-pools/wp_v2",
            json!({"expected_revision":2,"target_replicas":1}),
        ),
        (
            Method::POST,
            "/api/v1/admin/warm-pools/wp_v2/reconcile",
            json!({"expected_revision":2}),
        ),
    ]
}

#[tokio::test]
async fn keyed_warm_pool_writes_answer_200_202_409_410_and_422_by_ledger_state() {
    let fixture = fixture_with_pools(false, Some(Arc::new(Ledger)));
    for (method, path, body) in writes() {
        for (key, status, code) in [
            ("fresh", StatusCode::ACCEPTED, None),
            ("executing", StatusCode::ACCEPTED, None),
            ("settled", StatusCode::OK, None),
            (
                "reused",
                StatusCode::UNPROCESSABLE_ENTITY,
                Some("idempotency_key_reused"),
            ),
            ("retired", StatusCode::GONE, Some("warm_pool_gone")),
            ("draining", StatusCode::CONFLICT, Some("operator_conflict")),
        ] {
            let mut keyed = request(
                method.clone(),
                path,
                Some(body.clone()),
                [Capability::ConfigurePlatform],
            );
            keyed
                .headers_mut()
                .insert("Idempotency-Key", key.parse().unwrap());
            let response = fixture.app.clone().oneshot(keyed).await.unwrap();
            assert_eq!(response.status(), status, "{method} {path} {key}");
            let document = response_json(response).await;
            match code {
                Some(code) => assert_eq!(document["code"], code, "{method} {path} {key}"),
                None => assert_eq!(document["id"], "wp_v2", "{method} {path} {key}"),
            }
        }
    }
}

#[tokio::test]
async fn warm_pool_apis_replay_the_same_key_only_for_the_same_payload() {
    let fixture = fixture_with_pools(false, Some(Arc::new(Ledger)));
    for (method, path, body) in writes() {
        let mut changed = body.clone();
        if changed.get("target_replicas").is_some() {
            changed["target_replicas"] = json!(2);
        } else {
            changed["expected_revision"] = json!(3);
        }
        for (payload, expected_status) in [
            (body, StatusCode::OK),
            (changed, StatusCode::UNPROCESSABLE_ENTITY),
        ] {
            let mut replay = request(
                method.clone(),
                path,
                Some(payload),
                [Capability::ConfigurePlatform],
            );
            replay
                .headers_mut()
                .insert("Idempotency-Key", "settled".parse().unwrap());
            let response = fixture.app.clone().oneshot(replay).await.unwrap();
            assert_eq!(response.status(), expected_status, "{method} {path}");
            let document = response_json(response).await;
            if expected_status == StatusCode::OK {
                let mut expected = serde_json::to_value(view()).unwrap();
                if path == "/api/v1/admin/warm-pools" {
                    expected["disabled_pool"] = Value::Null;
                }
                assert_eq!(document, expected, "{method} {path}");
            } else {
                assert_eq!(document["code"], "idempotency_key_reused");
            }
        }
    }
}

#[tokio::test]
async fn resize_and_reconcile_keys_stay_optional_but_must_be_well_formed() {
    let fixture = fixture_with_pools(false, Some(Arc::new(Ledger)));
    for (method, path, body) in writes().into_iter().skip(1) {
        let unkeyed = send(
            &fixture.app,
            method.clone(),
            path,
            Some(body.clone()),
            [Capability::ConfigurePlatform],
        )
        .await;
        assert_eq!(unkeyed.status(), StatusCode::ACCEPTED, "{method} {path}");
        let mut malformed = request(method, path, Some(body), [Capability::ConfigurePlatform]);
        malformed
            .headers_mut()
            .insert("Idempotency-Key", "has space".parse().unwrap());
        let response = fixture.app.clone().oneshot(malformed).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    let document = crate::rest::openapi::document();
    let list = document.paths.paths["/api/v1/admin/warm-pools"]
        .get
        .as_ref()
        .unwrap();
    assert!(list.responses.responses.contains_key("409"));
    let resize = document.paths.paths["/api/v1/admin/warm-pools/{id}"]
        .put
        .as_ref()
        .unwrap();
    for status in ["200", "202", "409", "410", "422"] {
        assert!(resize.responses.responses.contains_key(status), "{status}");
    }
}
