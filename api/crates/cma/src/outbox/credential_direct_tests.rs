//! Direct revocation settles only after the owner's complete key listing
//! proves the exact keys are gone. Receipt settlement never takes this path.

use super::*;
use crate::dependency_test_support::{finish, Exchange, Peer};
use axum::http::{header, Method};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::task::JoinHandle;

const OWNER: &str = "fixture-owner";
const GRANT: &str = "synthetic-owner-bearer";
const MINT: &str = "original-mint";
const KEY: &str = "fixture-issued-key";

struct Grants;

#[async_trait::async_trait]
impl OwnerTokenSource for Grants {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        assert_eq!(owner.as_str(), OWNER);
        Ok(Some(SecretValue::new(GRANT.into())))
    }
}

fn issuer(peer: &Peer) -> Arc<KeyIssuer> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .unwrap();
    Arc::new(KeyIssuer::new(client, &peer.origin, "fixture"))
}

fn mint(issuer: &KeyIssuer, operation: &str) -> CredentialTarget {
    CredentialTarget::Mint {
        mint_op_id: operation.into(),
        provider_identity: issuer.provider_identity(),
        request_digest: "a".repeat(64),
    }
}

fn key(issuer: &KeyIssuer) -> CredentialTarget {
    CredentialTarget::Key {
        provider_identity: issuer.provider_identity(),
        provider_key_id: KEY.into(),
    }
}

fn retire(
    issuer: &Arc<KeyIssuer>,
    settlement: CredentialSettlement,
    target: CredentialTarget,
    custody: Arc<AtomicBool>,
) -> JoinHandle<Result<String, CredentialFailure>> {
    let issuer = issuer.clone();
    tokio::spawn(async move {
        CredentialRetirement {
            issuer: &issuer,
            grants: &Grants,
            exact_keys: None,
            settlement,
        }
        .retire_credential(&SubjectId::new(OWNER), &target, None, &|| {
            custody.load(Ordering::SeqCst)
        })
        .await
    })
}

fn direct(
    issuer: &Arc<KeyIssuer>,
    target: CredentialTarget,
) -> JoinHandle<Result<String, CredentialFailure>> {
    retire(
        issuer,
        CredentialSettlement::DirectRevocation,
        target,
        Arc::new(AtomicBool::new(true)),
    )
}

fn authorized(exchange: &Exchange) {
    assert_eq!(
        exchange.headers[header::AUTHORIZATION],
        format!("Bearer {GRANT}")
    );
    assert!(exchange.body.is_empty());
}

fn delete_of(exchange: &Exchange, id: &str) {
    assert_eq!(exchange.method, Method::DELETE);
    assert_eq!(exchange.uri.path(), format!("/api/v1/api-keys/{id}"));
    authorized(exchange);
}

fn listing(exchange: Exchange, keys: &[(&str, &str)]) {
    let rows: Vec<Value> = keys
        .iter()
        .map(|(id, name)| json!({"id": id, "name": name}))
        .collect();
    listing_rows(exchange, rows);
}

fn listing_rows(exchange: Exchange, rows: Vec<Value>) {
    assert_eq!(exchange.method, Method::GET);
    assert_eq!(exchange.uri.path(), "/api/v1/api-keys");
    authorized(&exchange);
    exchange.json(json!({ "keys": rows }));
}

fn issued_name(operation: &str) -> String {
    format!("cma:fixture:{operation}")
}

#[test]
fn credential_settlement_follows_the_receipts_flag() {
    assert_eq!(
        CredentialSettlement::from_receipts(true),
        CredentialSettlement::Receipts
    );
    assert_eq!(
        CredentialSettlement::from_receipts(false),
        CredentialSettlement::DirectRevocation
    );
}

#[tokio::test]
async fn d2_direct_key_deletion_or_proved_absence_settles() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);

    // Even a successful deletion settles only from the owner's raw inventory.
    let task = direct(&issuer, key(&issuer));
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    exchange.respond(204, "");
    listing(peer.next().await, &[("fixture-personal-key", "personal")]);
    let revoked = finish(task).await.unwrap();
    assert!(is_digest(&revoked));

    // A replay after the original deletion settles only from the complete listing.
    let task = direct(&issuer, key(&issuer));
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    exchange.respond(404, r#"{"error":"not_found"}"#);
    listing(
        peer.next().await,
        &[
            ("fixture-sibling-key", &issued_name("sibling-mint")),
            ("fixture-personal-key", "personal"),
        ],
    );
    let absent = finish(task).await.unwrap();
    assert!(is_digest(&absent));
    assert_ne!(revoked, absent);

    // A conflict settles once the exact ID is listed explicitly inactive.
    let task = direct(&issuer, key(&issuer));
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    exchange.respond(409, r#"{"error":"conflict"}"#);
    listing_rows(
        peer.next().await,
        vec![json!({"id": KEY, "name": issued_name(MINT), "is_active": false})],
    );
    assert_eq!(finish(task).await.unwrap(), absent);
    assert_eq!(peer.count(), 6);
}

#[tokio::test]
async fn d2_direct_key_still_active_or_unreadable_does_not_settle() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let still_listed = issued_name(MINT);
    let active = Err(CredentialFailure::Retry(AttemptError::Unavailable));

    let task = direct(&issuer, key(&issuer));
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    exchange.respond(404, "");
    listing(peer.next().await, &[(KEY, &still_listed)]);
    assert_eq!(finish(task).await, active);

    // A rename cannot hide a key that is still active after a 204.
    let task = direct(&issuer, key(&issuer));
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    exchange.respond(204, "");
    listing(peer.next().await, &[(KEY, "renamed-by-owner")]);
    assert_eq!(finish(task).await, active);

    // A conflict with the exact ID still listed active.
    let task = direct(&issuer, key(&issuer));
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    exchange.respond(409, "");
    listing_rows(
        peer.next().await,
        vec![json!({"id": KEY, "name": still_listed, "is_active": true})],
    );
    assert_eq!(finish(task).await, active);

    for ((status, body, expected), deleted) in [
        (
            401,
            "",
            CredentialFailure::Retry(AttemptError::ReauthorizationRequired),
        ),
        (408, "", CredentialFailure::Retry(AttemptError::Unavailable)),
        (429, "", CredentialFailure::Retry(AttemptError::Unavailable)),
        (503, "", CredentialFailure::Retry(AttemptError::Unavailable)),
        (
            403,
            "",
            CredentialFailure::Permanent(AttemptError::AuthorityMismatch),
        ),
        (
            200,
            "not json",
            CredentialFailure::Retry(AttemptError::ProofUnavailable),
        ),
    ]
    .into_iter()
    .zip([204, 404, 409].into_iter().cycle())
    {
        let task = direct(&issuer, key(&issuer));
        let exchange = peer.next().await;
        delete_of(&exchange, KEY);
        exchange.respond(deleted, "");
        let exchange = peer.next().await;
        assert_eq!(exchange.method, Method::GET);
        exchange.respond(status, body);
        assert_eq!(
            finish(task).await,
            Err(expected),
            "delete {deleted}, listing {status}"
        );
    }

    // Custody lost while the deletion was in flight: nothing is listed.
    let custody = Arc::new(AtomicBool::new(true));
    let task = retire(
        &issuer,
        CredentialSettlement::DirectRevocation,
        key(&issuer),
        custody.clone(),
    );
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    custody.store(false, Ordering::SeqCst);
    exchange.respond(204, "");
    assert_eq!(finish(task).await, Err(CredentialFailure::CustodyLost));
    assert_eq!(peer.count(), 19);
    assert_eq!(peer.count_route("GET", "/api/v1/api-keys"), 9);
}

#[tokio::test]
async fn d2_direct_key_deletion_failures_map_to_typed_retries() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    for (status, expected) in [
        (
            401,
            CredentialFailure::Retry(AttemptError::ReauthorizationRequired),
        ),
        (408, CredentialFailure::Retry(AttemptError::Unavailable)),
        (429, CredentialFailure::Retry(AttemptError::Unavailable)),
        (500, CredentialFailure::Retry(AttemptError::Unavailable)),
        (503, CredentialFailure::Retry(AttemptError::Unavailable)),
        (
            403,
            CredentialFailure::Permanent(AttemptError::AuthorityMismatch),
        ),
    ] {
        let task = direct(&issuer, key(&issuer));
        let exchange = peer.next().await;
        delete_of(&exchange, KEY);
        exchange.respond(status, "");
        assert_eq!(finish(task).await, Err(expected), "delete {status}");
    }
    assert_eq!(peer.count(), 6);
}

#[tokio::test]
async fn d2_direct_mint_revokes_only_its_exact_issued_keys_and_reverifies() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let issued = issued_name(MINT);
    let sibling = issued_name("sibling-mint");
    let prefix_only = issued_name("original-mint-later");

    let task = direct(&issuer, mint(&issuer, MINT));
    listing(
        peer.next().await,
        &[
            ("fixture-second-key", &issued),
            (KEY, &issued),
            ("fixture-sibling-key", &sibling),
            ("fixture-prefix-key", &prefix_only),
            ("fixture-foreign-key", "cma:other-deployment:original-mint"),
            ("fixture-personal-key", "personal"),
        ],
    );
    // Sorted provider IDs; an already deleted key answers 404.
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    exchange.respond(204, "");
    let exchange = peer.next().await;
    delete_of(&exchange, "fixture-second-key");
    exchange.respond(404, "");
    listing(
        peer.next().await,
        &[
            ("fixture-sibling-key", &sibling),
            ("fixture-prefix-key", &prefix_only),
        ],
    );
    let revoked = finish(task).await.unwrap();
    assert!(is_digest(&revoked));

    // A mint whose keys are already gone settles from two complete listings.
    let task = direct(&issuer, mint(&issuer, MINT));
    listing(peer.next().await, &[("fixture-sibling-key", &sibling)]);
    listing(peer.next().await, &[("fixture-sibling-key", &sibling)]);
    let replayed = finish(task).await.unwrap();
    assert_ne!(revoked, replayed);
    assert_eq!(peer.count(), 6);
}

#[tokio::test]
async fn d2_direct_mint_residual_failure_or_custody_loss_does_not_settle() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let issued = issued_name(MINT);

    // The key is still listed after its deletion answered.
    let task = direct(&issuer, mint(&issuer, MINT));
    listing(peer.next().await, &[(KEY, &issued)]);
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    exchange.respond(404, "");
    listing(peer.next().await, &[(KEY, &issued)]);
    assert_eq!(
        finish(task).await,
        Err(CredentialFailure::Retry(AttemptError::Unavailable))
    );

    // The confirmation listing is lost after the deletion.
    let task = direct(&issuer, mint(&issuer, MINT));
    listing(peer.next().await, &[(KEY, &issued)]);
    let exchange = peer.next().await;
    delete_of(&exchange, KEY);
    exchange.respond(204, "");
    peer.next().await.respond(503, "");
    assert_eq!(
        finish(task).await,
        Err(CredentialFailure::Retry(AttemptError::Unavailable))
    );

    for (status, expected) in [
        (
            401,
            CredentialFailure::Retry(AttemptError::ReauthorizationRequired),
        ),
        (429, CredentialFailure::Retry(AttemptError::Unavailable)),
        (
            404,
            CredentialFailure::Permanent(AttemptError::AuthorityMismatch),
        ),
    ] {
        let task = direct(&issuer, mint(&issuer, MINT));
        peer.next().await.respond(status, "");
        assert_eq!(finish(task).await, Err(expected), "listing {status}");
    }

    // Custody lost after the listing: no deletion is sent.
    let custody = Arc::new(AtomicBool::new(true));
    let task = retire(
        &issuer,
        CredentialSettlement::DirectRevocation,
        mint(&issuer, MINT),
        custody.clone(),
    );
    let exchange = peer.next().await;
    custody.store(false, Ordering::SeqCst);
    listing(exchange, &[(KEY, &issued)]);
    assert_eq!(finish(task).await, Err(CredentialFailure::CustodyLost));
    assert_eq!(peer.count(), 10);
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        2
    );
}

#[tokio::test]
async fn d2_direct_refuses_unnameable_or_foreign_targets_before_any_request() {
    let peer = Peer::start().await;
    let issuer = issuer(&peer);
    let invalid = Err(CredentialFailure::Permanent(AttemptError::InvalidPayload));
    for operation in [".", "..", &"m".repeat(129), "bad/operation"] {
        assert_eq!(
            finish(direct(&issuer, mint(&issuer, operation))).await,
            invalid
        );
    }
    let foreign = CredentialTarget::Key {
        provider_identity: "f".repeat(64),
        provider_key_id: KEY.into(),
    };
    assert_eq!(
        finish(direct(&issuer, foreign)).await,
        Err(CredentialFailure::Permanent(
            AttemptError::AuthorityMismatch
        ))
    );
    let supplied = CredentialTarget::Key {
        provider_identity: issuer.provider_identity(),
        provider_key_id: format!("provided-{}", "a".repeat(64)),
    };
    assert_eq!(
        finish(direct(&issuer, supplied)).await,
        Err(CredentialFailure::Permanent(
            AttemptError::AuthorityMismatch
        ))
    );
    assert_eq!(peer.count(), 0);
}

#[tokio::test]
async fn d2_receipt_settlement_never_deletes_or_lists_keys() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let current = Arc::new(AtomicBool::new(true));

    // A key-only target has no exact receipt port and stays pending.
    assert_eq!(
        finish(retire(
            &issuer,
            CredentialSettlement::Receipts,
            key(&issuer),
            current.clone()
        ))
        .await,
        Err(CredentialFailure::Retry(AttemptError::ProofUnavailable))
    );
    // A mint asks only for its exact retirement receipt.
    let task = retire(
        &issuer,
        CredentialSettlement::Receipts,
        mint(&issuer, MINT),
        current,
    );
    let exchange = peer.next().await;
    assert_eq!(exchange.method, Method::GET);
    assert_eq!(
        exchange.uri.path(),
        format!("/api/v1/api-key-issuances/{MINT}/retirement")
    );
    exchange.respond(404, "");
    assert_eq!(
        finish(task).await,
        Err(CredentialFailure::Retry(AttemptError::ProofUnavailable))
    );
    assert_eq!(peer.count(), 1);
    assert_eq!(peer.count_route("GET", "/api/v1/api-keys"), 0);
}
