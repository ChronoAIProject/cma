//! Without issuer receipts, a sealed retirement's credential debt settles
//! through the production Outbox composition by direct revocation, replays a
//! lost confirmation idempotently, and lets the parent publish Retired.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{
    extract::{Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    Json, Router,
};
use layer2_core::{
    sandbox::{store::SandboxStore, SandboxStatus},
    sandbox_shard_id, CompensationDebtKind, OutboxStatus,
};
use mongodb::bson::{doc, DateTime, Document};
use serde_json::json;

use super::tests::{await_rows, Grants, NativeHomes, GRANT};
use super::*;
use crate::{
    agent_manager::relay::WorkKind,
    outbox::{credential::CredentialSettlement, worker::OutboxWorker},
    sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    },
    shutdown::ShutdownCoordinator,
    store::outbox_debts::{
        AttemptResult, ClaimOutcome, CredentialTarget, DebtPayload, WriteDisposition,
    },
    worker_supervision::Workers,
};

const MINT: &str = "fixture-original-mint";
const ISSUED: &str = "fixture-issued-key";
const DIGEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// An issuer that serves only key creation, listing and deletion, as the
/// deployed NyxID does. It records every request it cannot serve.
#[derive(Default)]
struct KeyOnlyIssuer {
    keys: Mutex<BTreeMap<String, String>>,
    deletes: Mutex<Vec<(String, u16)>>,
    unsupported: Mutex<Vec<String>>,
    deleted_once: AtomicBool,
    lose_next_listing: AtomicBool,
    lost_listings: AtomicUsize,
}

async fn issue(State(issuer): State<Arc<KeyOnlyIssuer>>, request: Request) -> Response {
    let authorized = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&*format!("Bearer {GRANT}"));
    let path = request.uri().path().to_owned();
    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match (request.method().clone(), path.as_str()) {
        (Method::GET, "/api/v1/api-keys") => {
            // The confirmation after the first deletion is lost once.
            if issuer.lose_next_listing.swap(false, Ordering::SeqCst) {
                issuer.lost_listings.fetch_add(1, Ordering::SeqCst);
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let keys: Vec<_> = issuer
                .keys
                .lock()
                .unwrap()
                .iter()
                .map(|(id, name)| json!({"id": id, "name": name}))
                .collect();
            Json(json!({ "keys": keys })).into_response()
        }
        (Method::DELETE, deleted) if deleted.starts_with("/api/v1/api-keys/") => {
            let id = deleted.trim_start_matches("/api/v1/api-keys/").to_owned();
            let removed = issuer.keys.lock().unwrap().remove(&id).is_some();
            if removed && !issuer.deleted_once.swap(true, Ordering::SeqCst) {
                issuer.lose_next_listing.store(true, Ordering::SeqCst);
            }
            let status = if removed {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::NOT_FOUND
            };
            issuer.deletes.lock().unwrap().push((id, status.as_u16()));
            status.into_response()
        }
        _ => {
            issuer
                .unsupported
                .lock()
                .unwrap()
                .push(request.uri().to_string());
            StatusCode::NOT_FOUND.into_response()
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn direct_revocation_replays_404_and_publishes_retired() {
    let (database, store) = crate::store::MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = Arc::new(store);
    let member = store
        .seed_native_retirement_fixture("sbx_se7_direct_revocation")
        .await;
    let (sandbox_id, owner) = (member.sandbox_id.clone(), member.owner.clone());

    let ledger = Arc::new(KeyOnlyIssuer::default());
    ledger.keys.lock().unwrap().extend([
        (ISSUED.to_owned(), format!("cma:fixture:{MINT}")),
        (
            "fixture-sibling-key".to_owned(),
            "cma:fixture:fixture-sibling-mint".to_owned(),
        ),
        ("fixture-personal-key".to_owned(), "personal".to_owned()),
    ]);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().fallback(issue).with_state(ledger.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let issuer = Arc::new(KeyIssuer::new(reqwest::Client::new(), &base, "fixture"));

    // The original accepted mint and the key it issued, under this issuer.
    database
        .collection::<Document>("sandbox_credential_issuance")
        .insert_one(doc! {
            "_id": sandbox_id.as_str(), "record": {
                "operation_id": MINT, "sandbox_id": sandbox_id.as_str(),
                "owner": owner.as_str(), "generation": 1_i64,
                "identity": { "kind": "prepared", "provider_identity": issuer.provider_identity(),
                              "request_digest": DIGEST },
                "original_holder": "fixture-create-manager", "original_fence": 1_i64,
                "created_at": &member.created_at, "next_check_at": &member.created_at,
                "state": "accepted",
            },
        })
        .await
        .unwrap();
    database
        .collection::<Document>("sandbox_credentials")
        .insert_one(doc! {
            "_id": "fixture-custody-entry", "sandbox_id": sandbox_id.as_str(),
            "owner": owner.as_str(), "provider_key_id": ISSUED, "generation": 1_i64,
        })
        .await
        .unwrap();

    let request = RetireRequest {
        sandbox_id: &sandbox_id,
        owner: &owner,
        op_id: "fixture-owner-retirement",
        member: "fixture-first-manager",
        now_ms: DateTime::now().timestamp_millis(),
    };
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("the fixture admits one initial seal");
    };
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let outbox = store.outbox_debts();
    let now = DateTime::now().timestamp_millis();
    let candidates = outbox
        .due_in(&[sandbox_shard_id(sandbox_id.as_str())], now, 8)
        .await
        .unwrap();
    assert_eq!(candidates.len(), 2);
    let credential = candidates
        .iter()
        .find(|candidate| candidate.kind == CompensationDebtKind::CredentialRevoke)
        .unwrap();
    let DebtPayload::Credentials(targets) = &credential.payload else {
        panic!("the seal captures the exact credential targets");
    };
    let identity = issuer.provider_identity();
    assert_eq!(targets.len(), 2);
    assert!(targets.contains(&CredentialTarget::Mint {
        mint_op_id: MINT.into(),
        provider_identity: identity.clone(),
        request_digest: DIGEST.into(),
    }));
    assert!(targets.contains(&CredentialTarget::Key {
        provider_identity: identity,
        provider_key_id: ISSUED.into(),
    }));

    // Home release through the production adapter is proved by the composition
    // E2E; this fixture's home settles before the worker starts.
    let home = candidates
        .iter()
        .find(|candidate| candidate.kind == CompensationDebtKind::HomeStorageRelease)
        .unwrap();
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(home, "fixture-home-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the original home obligation must be claimable");
    };
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-home-absent".into()
                },
                now
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let retention = Duration::from_secs(60);
    assert_eq!(
        store
            .publish_retirement(&target, now, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending,
        "the credential obligation still holds the parent"
    );

    // Compose exactly what production composes with receipts disabled.
    let local = "fixture-member";
    let crate::composition::agent_manager::ShardRouting {
        dispatch,
        membership,
        ..
    } = crate::composition::agent_manager::shard_routing(
        local,
        "https://example.invalid",
        None,
        &store,
    )
    .unwrap();
    let workers = Workers::new();
    let activity = workers.get("outbox");
    let effects = super::credential_effects(issuer.clone(), Arc::new(Grants), false);
    assert_eq!(effects.settlement, CredentialSettlement::DirectRevocation);
    assert!(effects.exact_keys.is_none());
    let mut worker = Some(super::dependencies(
        &store,
        dispatch.clone(),
        membership.outbox_wake(),
        activity.clone(),
        super::OutboxEffects {
            adapter: Arc::new(NativeHomes::new(&base)),
            credentials: Some(effects),
            channels: None,
        },
    ));
    let wake = membership
        .post_commit_wake(None, dispatch, local.into())
        .unwrap();
    let mut shutdown = ShutdownCoordinator::new();
    membership.register(&mut shutdown);
    ControlPlaneComposition::register_outbox_worker(
        &mut worker,
        &mut shutdown,
        OutboxWorker::spawn,
    );
    wake.committed(&sandbox_id, WorkKind::Outbox);

    let rows =
        database.collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
    let settled = await_rows(&rows, std::slice::from_ref(&credential.debt_key), "settled").await;
    assert_eq!(shutdown.drain().await, 0);
    assert_eq!(activity.snapshot().state, "stopped");

    // The first attempt deleted the issued key, then lost its confirmation.
    // The replay answered 404 for the same key and proved its absence.
    assert_eq!(ledger.lost_listings.load(Ordering::SeqCst), 1);
    assert_eq!(
        *ledger.deletes.lock().unwrap(),
        vec![(ISSUED.to_owned(), 204), (ISSUED.to_owned(), 404)]
    );
    assert_eq!(
        ledger
            .keys
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            "fixture-personal-key".to_owned(),
            "fixture-sibling-key".to_owned()
        ]
    );
    assert!(
        ledger.unsupported.lock().unwrap().is_empty(),
        "direct revocation uses only key listing and deletion: {:?}",
        ledger.unsupported.lock().unwrap()
    );
    let row = &settled[0];
    assert!(row
        .get_document("settlement")
        .unwrap()
        .get_str("evidence_id")
        .is_ok());
    assert!(row.get("claim").is_none());

    let RetirementPublication::Retired { purge_after } = store
        .publish_retirement(&target, DateTime::now().timestamp_millis(), retention)
        .await
        .unwrap()
    else {
        panic!("every original obligation is settled");
    };
    let retired = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert_eq!(retired.purge_after.as_deref(), Some(purge_after.as_str()));

    server.abort();
    database.drop().await.unwrap();
}
