use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
};
use base64::Engine as _;
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer2_core::sandbox::agent_io::store::PageRequest;
use serde_json::json;

use super::responses_receipt_fixture::{read_json, run_on_large_stack, ResponsesHarness};
use super::test_fixture::Reply;
use crate::auth::persistence::test_observer::ReadGate;

const SUBMIT: &str = "/api/v2/agents/agt_fixture/responses";
const RECEIPT: &str = "/api/v2/agents/agt_fixture/responses/receipt";
const KEY: &str = "input-recovery";
const INPUT: &str = "Recover this input";

fn bearer(label: &str) -> String {
    let claims = json!({"sub":"owner", "token_type":"access", "jti":label});
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string());
    format!("e30.{encoded}.fixture-signature")
}

async fn provider_reply(h: &ResponsesHarness) -> Reply {
    let expiry = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let reply = Reply::json(json!({
        "active":true, "sub":"owner", "token_type":"access", "exp":expiry,
        "permissions":["cma:sandbox:use"],
    }));
    *h.auth_fixture.provider.introspection.write().await = reply.clone();
    reply
}

fn post(h: &ResponsesHarness, path: &str, bearer: &str, key: &str, input: &str) -> Request<Body> {
    let mut request = h.request(
        Method::POST,
        path,
        Some(key),
        Some(json!({"stream":true, "input":input})),
    );
    request.headers_mut().remove(header::COOKIE);
    request.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {bearer}").parse().unwrap(),
    );
    request
}

fn custody_insertions(h: &ResponsesHarness) -> usize {
    h.auth_fixture
        .observed_store
        .api_bearer_insertions
        .load(Ordering::Relaxed)
}

#[test]
fn input_receipt_preserves_the_original_bearer_namespace_without_writing_custody() {
    run_on_large_stack(|| async {
        let expiry = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        let finite_bearer = json!({
            "active":true, "sub":"owner", "token_type":"access", "exp":expiry,
            "permissions":["cma:sandbox:use"],
        });
        let key_evidence = json!({
            "active":true, "sub":"owner", "token_type":"api_key",
            "aud":"fixture-agent-key-service", "scope":"proxy", "permissions":["cma:sandbox:use"],
        });
        let mut finite_key = key_evidence.clone();
        finite_key["exp"] = json!(expiry);
        let original_key = "nyxid_ag_fixture-original";
        let replacement_key = "nyxid_ag_fixture-replacement";
        for (original, replacement, evidence) in [
            (bearer("original"), bearer("replacement"), finite_bearer),
            (original_key.into(), replacement_key.into(), finite_key),
            (original_key.into(), replacement_key.into(), key_evidence),
        ] {
            check_receipt_namespace(&original, &replacement, evidence).await;
        }
    });
}

async fn check_receipt_namespace(original: &str, replacement: &str, evidence: serde_json::Value) {
    let (h, _) = ResponsesHarness::with_read_only_input_receipts(true).await;
    let expiry = evidence["exp"]
        .as_u64()
        .map(|s| SystemTime::UNIX_EPOCH + Duration::from_secs(s));
    *h.auth_fixture.provider.introspection.write().await = Reply::json(evidence);
    let first = h.send(post(&h, SUBMIT, original, KEY, INPUT)).await;
    assert_eq!(first.status(), StatusCode::OK);
    let record = h.queued_head().await;
    let envelope = &record.receipt.envelope;
    let custody = h
        .auth_fixture
        .auth
        .retained_api_custody(
            envelope.actor.ordinary_subject().unwrap(),
            &envelope.authorization,
        )
        .await
        .unwrap();
    assert_eq!(custody.expires_at, expiry);
    let replay = h.send(post(&h, SUBMIT, original, KEY, INPUT)).await;
    assert_eq!(replay.status(), StatusCode::OK);
    for header in ["x-cma-command-id", "x-cma-response-id"] {
        assert_eq!(first.headers()[header], replay.headers()[header]);
    }
    let writes = custody_insertions(&h);
    assert!(writes > 0, "observe custody at the admission boundary");
    let (status, receipt) = read_json(h.send(post(&h, RECEIPT, original, KEY, INPUT)).await).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        receipt["receipt"]["command_id"],
        first.headers()["x-cma-command-id"].to_str().unwrap()
    );
    assert_eq!(
        receipt["receipt"]["response_id"],
        first.headers()["x-cma-response-id"].to_str().unwrap()
    );
    assert_eq!(
        custody_insertions(&h),
        writes,
        "receipt hit must not attempt an insert"
    );
    for (credential, key) in [(original, "unused-key"), (replacement, KEY)] {
        let (status, missing) =
            read_json(h.send(post(&h, RECEIPT, credential, key, INPUT)).await).await;
        assert_eq!(status, StatusCode::OK);
        assert!(missing.is_null());
        assert_eq!(
            custody_insertions(&h),
            writes,
            "receipt miss must not attempt an insert"
        );
    }
    let (status, conflict) = read_json(
        h.send(post(&h, RECEIPT, original, KEY, "Different input"))
            .await,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "agent_command_key_conflict");
    assert_eq!(custody_insertions(&h), writes);
    assert_eq!(
        h.auth_fixture
            .auth
            .retained_api_custody(
                envelope.actor.ordinary_subject().unwrap(),
                &envelope.authorization
            )
            .await
            .unwrap(),
        custody
    );
    let records = h
        .sandbox_store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap();
    assert_eq!(records.items, vec![record]);
}

fn hold_custody_read(h: &ResponsesHarness) -> Arc<ReadGate> {
    let gate = Arc::new(ReadGate::default());
    *h.auth_fixture.observed_store.held_read.lock().unwrap() = Some(("api_bearer", gate.clone()));
    gate
}

async fn reached(gate: &ReadGate) {
    tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
        .await
        .expect("receipt lookup should reach the custody read gate");
}

#[test]
fn input_receipt_rechecks_the_provider_after_custody_io() {
    run_on_large_stack(|| async {
        let (h, _) = ResponsesHarness::with_read_only_input_receipts(true).await;
        let active = provider_reply(&h).await;
        let original = bearer("original");
        assert_eq!(
            h.send(post(&h, SUBMIT, &original, KEY, INPUT))
                .await
                .status(),
            StatusCode::OK
        );
        let writes = custody_insertions(&h);
        for (reply, status, code) in [
            (
                Reply::json(json!({"active":false})),
                StatusCode::FORBIDDEN,
                "command_authority_required",
            ),
            (
                Reply::json(json!({"active":"invalid"})),
                StatusCode::SERVICE_UNAVAILABLE,
                "response_unavailable",
            ),
        ] {
            let gate = hold_custody_read(&h);
            let request = tokio::spawn(h.send(post(&h, RECEIPT, &original, KEY, INPUT)));
            reached(&gate).await;
            *h.auth_fixture.provider.introspection.write().await = reply;
            gate.release.notify_one();
            let (actual, payload) = read_json(request.await.unwrap()).await;
            assert_eq!(actual, status, "{payload}");
            assert_eq!(payload["error"]["code"], code);
            assert_eq!(custody_insertions(&h), writes);
            *h.auth_fixture.provider.introspection.write().await = active.clone();
        }
    });
}

#[test]
fn input_receipt_store_failure_and_cancellation_leave_custody_untouched() {
    run_on_large_stack(|| async {
        let (h, _) = ResponsesHarness::with_read_only_input_receipts(true).await;
        provider_reply(&h).await;
        let unknown = bearer("unseen");
        let store = &h.auth_fixture.observed_store;
        store.fail_api_bearer_read.store(true, Ordering::Relaxed);
        let (status, error) =
            read_json(h.send(post(&h, RECEIPT, &unknown, KEY, INPUT)).await).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error["error"]["code"], "response_unavailable");
        assert_eq!(custody_insertions(&h), 0);
        store.fail_api_bearer_read.store(false, Ordering::Relaxed);
        let gate = hold_custody_read(&h);
        let request = tokio::spawn(h.send(post(&h, RECEIPT, &unknown, KEY, INPUT)));
        reached(&gate).await;
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
        assert_eq!(custody_insertions(&h), 0);
        let records = h
            .sandbox_store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap();
        assert!(records.items.is_empty());
    });
}

#[test]
fn read_only_input_receipts_are_opt_in() {
    run_on_large_stack(|| async {
        let (h, _) = ResponsesHarness::new().await;
        provider_reply(&h).await;
        let (status, result) = read_json(
            h.send(post(&h, RECEIPT, &bearer("unseen"), KEY, INPUT))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(result.is_null());
        assert_eq!(custody_insertions(&h), 1);
    });
}
