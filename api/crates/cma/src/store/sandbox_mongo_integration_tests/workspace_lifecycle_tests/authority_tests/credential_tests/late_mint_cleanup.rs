use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::sandbox::{IssuanceIdentity, IssuanceState};
use crate::store::outbox_debts::{
    AttemptResult, ClaimOutcome, CredentialTarget, DebtPayload, WriteDisposition,
};
use axum::http::{header::AUTHORIZATION, HeaderValue, Method, StatusCode};
use layer2_core::OutboxStatus;

mod restart;

const KEYS_PATH: &str = "/api/v1/api-keys";
const KEY_ID: &str = "fixture-provider-key";

#[derive(Clone, Copy)]
enum ProviderKeyUpdate {
    Unchanged,
    Removed,
    Inactive,
}

use ProviderKeyUpdate::{Inactive, Removed, Unchanged};

pub(super) fn assert_revoke(request: &Exchange, owner_grant: &HeaderValue) {
    assert_eq!(request.method, Method::DELETE);
    assert_eq!(request.uri.path(), format!("{KEYS_PATH}/{KEY_ID}"));
    assert!(request.uri.query().is_none());
    assert_eq!(request.headers.get(AUTHORIZATION), Some(owner_grant));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_revokes_once_and_leaves_no_active_key() {
    verify_late_mint_cleanup(&[(StatusCode::NO_CONTENT, Removed)], 0, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_checks_absence_after_a_lost_revoke_reply() {
    for (status, applied) in [
        (StatusCode::NOT_FOUND, Removed),
        (StatusCode::CONFLICT, Inactive),
    ] {
        // The provider applied the first DELETE, but the gateway lost its reply.
        verify_late_mint_cleanup(
            &[(StatusCode::BAD_GATEWAY, applied), (status, Unchanged)],
            0,
            false,
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_retries_transient_revoke_at_the_same_fence() {
    verify_late_mint_cleanup(
        &[
            (StatusCode::SERVICE_UNAVAILABLE, Unchanged),
            (StatusCode::NO_CONTENT, Removed),
        ],
        0,
        false,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_stops_after_two_unavailable_revokes() {
    verify_late_mint_cleanup(&[(StatusCode::SERVICE_UNAVAILABLE, Unchanged); 2], 1, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_keeps_custody_when_refusals_leave_the_key_active() {
    for status in [StatusCode::NOT_FOUND, StatusCode::CONFLICT] {
        verify_late_mint_cleanup(&[(status, Unchanged); 2], 1, false).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_late_mint_revokes_a_renamed_active_key_after_an_empty_sweep() {
    verify_late_mint_cleanup(
        &[
            (StatusCode::CONFLICT, Unchanged),
            (StatusCode::NO_CONTENT, Removed),
        ],
        0,
        true,
    )
    .await;
}

async fn verify_late_mint_cleanup(
    revoke_responses: &[(StatusCode, ProviderKeyUpdate)],
    expected_active: usize,
    settle_empty_sweep: bool,
) {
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

    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &intent.identity
    else {
        panic!("the dispatched mint must retain its provider identity");
    };
    let expected_debt = DebtPayload::Credentials(vec![CredentialTarget::Mint {
        mint_op_id: intent.operation_id.clone(),
        provider_identity: provider_identity.clone(),
        request_digest: request_digest.clone(),
    }]);
    let outbox = observer.outbox_debts();
    let shard = layer2_core::sandbox_shard_id(f.claim.id.as_str());
    let due = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
    let [debt] = due.as_slice() else {
        panic!("retirement must retain the original mint debt");
    };
    assert_eq!(debt.payload, expected_debt);
    if settle_empty_sweep {
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(debt, "fixture-empty-sweep", now_ms, now_ms + 60_000)
            .await
            .unwrap()
        else {
            panic!("the sweep must claim the original mint debt");
        };
        assert!(owner_inventory(&mut f, &owner_grant, &[]).await.is_empty());
        assert_eq!(
            outbox
                .finish_claim(
                    &claim,
                    AttemptResult::Settled {
                        evidence_id: "a".repeat(64)
                    },
                    now_ms
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
        assert!(outbox
            .due_in(&[shard], now_ms, 10)
            .await
            .unwrap()
            .is_empty());
    }

    let mut keys = vec![json!({"id": KEY_ID, "name": key_name, "is_active": true})];
    accepted(mint);
    if settle_empty_sweep {
        // Provider-side renaming preserves the live key ID.
        keys[0]["name"] = json!("renamed-provider-key");
    }
    for &(status, applied) in revoke_responses {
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
        match applied {
            Unchanged => {}
            Removed => assert!(keys.pop().is_some()),
            Inactive => keys[0]["is_active"] = json!(false),
        }
        revoke.respond(status.as_u16(), "");
        if matches!(status, StatusCode::NOT_FOUND | StatusCode::CONFLICT) {
            let listing = tokio::select! {
                listing = f.peer.next() => listing,
                result = &mut issuing => panic!("revoke refusal must be verified: {result:?}"),
            };
            answer_inventory(listing, &owner_grant, &keys);
        }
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
    assert_eq!(
        f.custody.issuance(&f.claim).await.unwrap().as_ref(),
        Some(&intent)
    );
    assert_eq!(
        observer.get_sandbox(&f.claim.id).await.unwrap(),
        Some(retiring)
    );

    if expected_active > 0 {
        assert_eq!(outbox.due_in(&[shard], now_ms, 10).await.unwrap(), due);
    }
    let inventory = read_provider_inventory(&mut f, &owner_grant, &keys).await;
    let active: Vec<_> = inventory
        .iter()
        .filter(|key| key["is_active"] == true)
        .collect();
    assert_eq!(active.len(), expected_active);
    for key in active {
        assert_eq!(key["id"], KEY_ID);
        assert_eq!(key["name"], key_name);
    }
    f.cleanup().await;
}

fn answer_inventory(listing: Exchange, owner_grant: &HeaderValue, keys: &[Value]) {
    assert_eq!(listing.method, Method::GET);
    assert_eq!(listing.uri.path(), KEYS_PATH);
    assert_eq!(listing.headers.get(AUTHORIZATION), Some(owner_grant));
    listing.json(json!(keys));
}

pub(super) async fn owner_inventory(
    f: &mut Fixture,
    owner_grant: &HeaderValue,
    keys: &[Value],
) -> Vec<crate::auth::keys::OwnedKey> {
    let owner_token = owner_grant
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap()
        .to_owned();
    let issuer = f.issuer.clone();
    let inventory = tokio::spawn(async move { issuer.owned_keys(&owner_token).await });
    answer_inventory(f.peer.next().await, owner_grant, keys);
    inventory.await.unwrap().unwrap()
}

async fn read_provider_inventory(
    f: &mut Fixture,
    owner_grant: &HeaderValue,
    keys: &[Value],
) -> Vec<Value> {
    let endpoint = format!("{}{KEYS_PATH}", f.peer.origin);
    let grant = owner_grant.clone();
    let inventory = tokio::spawn(async move {
        reqwest::Client::new()
            .get(endpoint)
            .header(AUTHORIZATION, grant)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Vec<Value>>()
            .await
            .unwrap()
    });
    answer_inventory(f.peer.next().await, owner_grant, keys);
    inventory.await.unwrap()
}
