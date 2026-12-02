use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::sandbox::IssuanceState;
use axum::http::{header::AUTHORIZATION, HeaderValue, Method, StatusCode};

const KEYS_PATH: &str = "/api/v1/api-keys";
const KEY_ID: &str = "fixture-provider-key";

pub(super) fn assert_revoke(request: &Exchange, owner_grant: &HeaderValue) {
    assert_eq!(request.method, Method::DELETE);
    assert_eq!(request.uri.path(), format!("{KEYS_PATH}/{KEY_ID}"));
    assert!(request.uri.query().is_none());
    assert_eq!(request.headers.get(AUTHORIZATION), Some(owner_grant));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_revokes_once_and_leaves_no_active_key() {
    verify_late_mint_cleanup(&[StatusCode::NO_CONTENT], 0).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_treats_not_found_and_conflict_as_settled() {
    for status in [StatusCode::NOT_FOUND, StatusCode::CONFLICT] {
        verify_late_mint_cleanup(&[status], 0).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_retries_transient_revoke_at_the_same_fence() {
    verify_late_mint_cleanup(
        &[StatusCode::SERVICE_UNAVAILABLE, StatusCode::NO_CONTENT],
        0,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_stops_after_one_retry_and_retains_the_issuance_intent() {
    verify_late_mint_cleanup(&[StatusCode::SERVICE_UNAVAILABLE; 2], 1).await;
}

async fn verify_late_mint_cleanup(revoke_responses: &[StatusCode], expected_active: usize) {
    let mut f = Fixture::new("late_mint_cleanup").await;
    let original = f.operation.as_ref().unwrap().lease.clone();
    let mut issuing = f.issue(1);
    let mint = tokio::select! {
        mint = f.prepare() => mint,
        result = &mut issuing => panic!("issuance must reach the provider: {result:?}"),
    };
    let owner_grant = mint.headers[AUTHORIZATION].clone();
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    assert_eq!(intent.state, IssuanceState::Unknown);
    assert_eq!(intent.original_fence, original.originating_fence());
    let body: Value = serde_json::from_slice(&mint.body).unwrap();
    let key_name = format!("cma:work-contract:{}", intent.operation_id);
    assert_eq!(body["name"], key_name);

    let now_ms = f
        .store
        .sandbox_phases("provisioning")
        .server_time_ms()
        .await
        .unwrap();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-retire-late-mint",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must preempt the still in-flight mint");
    };
    assert!(receipt.op_fence > original.op_fence);
    let observer = peer(&f.name).await;
    let retiring = observer.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);

    let mut active_keys = vec![json!({"id": KEY_ID, "name": key_name})];
    accepted(mint);
    for &status in revoke_responses {
        if matches!(status, StatusCode::NOT_FOUND | StatusCode::CONFLICT) {
            // A concurrent cleanup removed the key before this DELETE arrived.
            assert!(active_keys.pop().is_some());
        }
        let revoke = tokio::select! {
            revoke = f.peer.next() => revoke,
            result = &mut issuing => panic!("late mint must be revoked: {result:?}"),
        };
        assert_revoke(&revoke, &owner_grant);
        assert_eq!(
            f.custody.issuance(&f.claim).await.unwrap().as_ref(),
            Some(&intent)
        );
        assert_eq!(
            observer.get_sandbox(&f.claim.id).await.unwrap().as_ref(),
            Some(&retiring)
        );
        if status == StatusCode::NO_CONTENT {
            assert!(active_keys.pop().is_some());
        }
        revoke.respond(status.as_u16(), "");
    }
    let outcome = tokio::select! {
        outcome = &mut issuing => outcome.unwrap().unwrap(),
        request = f.peer.next() => panic!("unexpected issuer request: {} {}", request.method, request.uri.path()),
    };
    assert!(matches!(outcome, Err(CredentialError::Uncertain)));
    assert_eq!(f.peer.count_route("POST", KEYS_PATH), 1);
    assert_eq!(
        f.peer
            .count_route("DELETE", &format!("{KEYS_PATH}/{KEY_ID}")),
        revoke_responses.len()
    );
    assert!(f.custody.list(&f.claim.id).await.unwrap().is_empty());
    assert_eq!(f.custody.issuance(&f.claim).await.unwrap(), Some(intent));
    assert_eq!(
        observer.get_sandbox(&f.claim.id).await.unwrap(),
        Some(retiring)
    );

    let owner_token = owner_grant
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap()
        .to_owned();
    let issuer = f.issuer.clone();
    let inventory = tokio::spawn(async move { issuer.owned_keys(&owner_token).await });
    let listing = f.peer.next().await;
    assert_eq!(listing.method, Method::GET);
    assert_eq!(listing.uri.path(), KEYS_PATH);
    assert_eq!(listing.headers.get(AUTHORIZATION), Some(&owner_grant));
    listing.json(json!(active_keys));
    let active = inventory.await.unwrap().unwrap();
    assert_eq!(active.len(), expected_active);
    for key in active {
        assert_eq!(key.id, KEY_ID);
        assert_eq!(
            format!("cma:work-contract:{}", key.credential_id),
            body["name"]
        );
    }
    f.cleanup().await;
}
