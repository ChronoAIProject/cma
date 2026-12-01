use super::*;
use crate::dependency_test_support::{finish, Exchange, Peer};
use axum::http::{header, Method};
use layer2_core::{CompensationDebtKind, DeterministicKeyTree, ServiceId};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::task::JoinHandle;

const OWNER: &str = "fixture-owner";
const GRANT: &str = "synthetic-owner-bearer";
const MINT: &str = "original-mint";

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

fn target(issuer: &KeyIssuer, operation: &str, digest: String) -> CredentialTarget {
    CredentialTarget::Mint {
        mint_op_id: operation.into(),
        provider_identity: issuer.provider_identity(),
        request_digest: digest,
    }
}

fn retire(
    issuer: Arc<KeyIssuer>,
    target: CredentialTarget,
    custody: Arc<AtomicBool>,
    key: Option<DerivedOpKey>,
) -> JoinHandle<Result<String, CredentialFailure>> {
    tokio::spawn(async move {
        CredentialRetirement {
            issuer: &issuer,
            grants: &Grants,
            exact_keys: None,
        }
        .retire_credential(&SubjectId::new(OWNER), &target, key.as_ref(), &|| {
            custody.load(Ordering::SeqCst)
        })
        .await
    })
}

fn current() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(true))
}

fn verify_lookup(exchange: &Exchange, operation: &str, digest: &str) {
    assert_eq!(exchange.method, Method::GET);
    assert_eq!(
        exchange.uri.path(),
        format!("/api/v1/api-key-issuances/{operation}/retirement")
    );
    assert_eq!(
        exchange.uri.query(),
        Some(format!("request_sha256={digest}").as_str())
    );
    assert_eq!(
        exchange.headers[header::AUTHORIZATION],
        format!("Bearer {GRANT}")
    );
    assert!(exchange.body.is_empty());
}

fn receipt(operation: &str, digest: &str, revoked: bool) -> Value {
    let mut value = json!({
        "operation_id": operation, "owner": OWNER, "request_sha256": digest,
        "receipt_id": "fixture-receipt", "revision": 7,
        "state": if revoked { "revoked" } else { "no_issuance" },
    });
    if revoked {
        value["key_id"] = json!("fixture-key");
    }
    value
}

/// Controls the original POST barrier in the issuer fixture. B2 can feed its
/// real admitted request and subsequent receipt lookup into the same fixture.
pub(crate) struct HeldMint {
    exchange: Exchange,
    operation: String,
    owner: String,
    digest: String,
    disposition: Option<Value>,
}

impl HeldMint {
    pub(crate) fn new(exchange: Exchange, operation: &str, owner: &str, digest: &str) -> Self {
        assert_eq!(exchange.method, Method::POST);
        assert_eq!(exchange.uri.path(), "/api/v1/api-keys");
        assert_eq!(format!("{:x}", Sha256::digest(&exchange.body)), digest);
        Self {
            exchange,
            operation: operation.into(),
            owner: owner.into(),
            digest: digest.into(),
            disposition: None,
        }
    }

    pub(crate) fn seal(&mut self, lookup: Exchange) -> Value {
        assert_eq!(lookup.method, Method::GET);
        assert_eq!(
            lookup.uri.path(),
            format!("/api/v1/api-key-issuances/{}/retirement", self.operation)
        );
        assert_eq!(
            lookup.uri.query(),
            Some(format!("request_sha256={}", self.digest).as_str())
        );
        assert_eq!(
            lookup.headers[header::AUTHORIZATION],
            self.exchange.headers[header::AUTHORIZATION]
        );
        let disposition = self
            .disposition
            .get_or_insert_with(|| {
                let mut value = receipt(&self.operation, &self.digest, false);
                value["owner"] = json!(self.owner);
                value
            })
            .clone();
        lookup.json(disposition.clone());
        disposition
    }

    pub(crate) fn release(self) -> usize {
        if self.disposition.is_some() {
            self.exchange.respond(409, "mint was retired by the issuer");
            0
        } else {
            self.exchange.respond(201, "unexpected active key");
            1
        }
    }
}

#[tokio::test]
async fn d2_outbox_revoked_and_no_issuance_settle() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let digest = "a".repeat(64);
    let mut ids = Vec::new();
    for revoked in [true, false] {
        let task = retire(
            issuer.clone(),
            target(&issuer, MINT, digest.clone()),
            current(),
            None,
        );
        let exchange = peer.next().await;
        verify_lookup(&exchange, MINT, &digest);
        exchange.json(receipt(MINT, &digest, revoked));
        let id = finish(task).await.unwrap();
        assert!(is_digest(&id));
        ids.push(id);
    }
    assert_ne!(ids[0], ids[1]);
    assert_eq!(peer.count(), 2);
}

#[tokio::test]
async fn d2_outbox_receipt_202_and_404_do_not_settle() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let digest = "a".repeat(64);
    for (status, code) in [
        (202, AttemptError::ProofUnavailable),
        (404, AttemptError::ProofUnavailable),
        (401, AttemptError::ReauthorizationRequired),
        (429, AttemptError::Unavailable),
        (503, AttemptError::Unavailable),
    ] {
        let task = retire(
            issuer.clone(),
            target(&issuer, MINT, digest.clone()),
            current(),
            None,
        );
        let exchange = peer.next().await;
        verify_lookup(&exchange, MINT, &digest);
        exchange.respond(status, receipt(MINT, &digest, true).to_string());
        assert_eq!(finish(task).await, Err(CredentialFailure::Retry(code)));
    }
    assert_eq!(peer.count(), 5);
}

#[tokio::test]
async fn d2_outbox_wrong_issuer_owner_digest_or_disposition_has_no_custody_effect() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let digest = "a".repeat(64);
    let wrong_issuer = CredentialTarget::Mint {
        mint_op_id: MINT.into(),
        provider_identity: "foreign-issuer".into(),
        request_digest: digest.clone(),
    };
    let refused = Err(CredentialFailure::Permanent(
        AttemptError::AuthorityMismatch,
    ));
    assert_eq!(
        finish(retire(issuer.clone(), wrong_issuer, current(), None)).await,
        refused
    );
    assert_eq!(peer.count(), 0);

    for (field, value) in [
        ("operation_id", json!("foreign-mint")),
        ("owner", json!("foreign-owner")),
        ("request_sha256", json!("b".repeat(64))),
        ("revision", json!(0)),
        ("receipt_id", json!("")),
        ("state", json!("no_issuance")),
        ("key_id", Value::Null),
    ] {
        let task = retire(
            issuer.clone(),
            target(&issuer, MINT, digest.clone()),
            current(),
            None,
        );
        let exchange = peer.next().await;
        verify_lookup(&exchange, MINT, &digest);
        let mut invalid = receipt(MINT, &digest, true);
        invalid[field] = value;
        exchange.json(invalid);
        assert_eq!(finish(task).await, refused);
    }
    assert_eq!(peer.count(), 7);
}

#[tokio::test]
async fn d2_outbox_mint_delayed_past_retire_is_tombstoned() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let prepare = {
        let issuer = issuer.clone();
        tokio::spawn(async move {
            issuer
                .prepare_mint(
                    MINT,
                    &SubjectId::new(OWNER),
                    GRANT,
                    &[ServiceId::new("chrono-llm-public")],
                )
                .await
        })
    };
    let services = peer.next().await;
    assert_eq!(services.uri.path(), "/api/v1/user-services");
    services.json(json!([{"id":"fixture-service","slug":"chrono-llm-public","is_active":true}]));
    let scope = peer.next().await;
    assert_eq!(scope.uri.path(), "/api/v1/api-keys/scope-plan");
    let body = serde_json::from_slice(&scope.body).unwrap();
    scope.json(crate::auth::keys::scope_plan_fixture(
        OWNER,
        &body,
        &["fixture-node"],
    ));
    let prepared = finish(prepare).await.unwrap();
    let digest = prepared.request_digest().to_owned();
    let mint = tokio::spawn(async move { prepared.dispatch().await });
    let mut held = HeldMint::new(peer.next().await, MINT, OWNER, &digest);

    let task = retire(
        issuer.clone(),
        target(&issuer, MINT, digest.clone()),
        current(),
        None,
    );
    let lookup = peer.next().await;
    verify_lookup(&lookup, MINT, &digest);
    let disposition = held.seal(lookup);
    let settled = finish(task).await.unwrap();

    assert_eq!(held.release(), 0);
    assert_eq!(finish(mint).await.unwrap_err().http_status, Some(409));

    let replay = retire(
        issuer.clone(),
        target(&issuer, MINT, digest.clone()),
        current(),
        None,
    );
    let lookup = peer.next().await;
    verify_lookup(&lookup, MINT, &digest);
    lookup.json(disposition);
    assert_eq!(finish(replay).await.unwrap(), settled);
    assert_eq!(peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert_eq!(
        peer.count_route("GET", "/api/v1/api-key-issuances/original-mint/retirement"),
        2
    );
}

#[tokio::test]
async fn d2_outbox_takeover_reuses_original_mint_identity() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let digest = "a".repeat(64);
    let key = |fence| {
        DeterministicKeyTree::new("sandbox-fixture", "retire", fence).compensation_effect_key(
            CompensationDebtKind::CredentialRevoke,
            "retire",
            MINT,
        )
    };
    let stale = current();
    let first = retire(
        issuer.clone(),
        target(&issuer, MINT, digest.clone()),
        stale.clone(),
        Some(key(7)),
    );
    let held = peer.next().await;
    verify_lookup(&held, MINT, &digest);
    stale.store(false, Ordering::SeqCst);
    held.json(receipt(MINT, &digest, false));
    assert_eq!(finish(first).await, Err(CredentialFailure::CustodyLost));
    let second = retire(
        issuer.clone(),
        target(&issuer, MINT, digest.clone()),
        current(),
        Some(key(8)),
    );
    let replay = peer.next().await;
    verify_lookup(&replay, MINT, &digest);
    replay.json(receipt(MINT, &digest, false));
    assert!(is_digest(&finish(second).await.unwrap()));
    assert_eq!(peer.count(), 2);
}

#[tokio::test]
async fn d2_outbox_key_only_requires_exact_terminal_receipt() {
    struct ExactReceipt(&'static str);

    #[async_trait::async_trait]
    impl ExactKeyRetirement for ExactReceipt {
        async fn revoke_with_receipt(
            &self,
            owner: &SubjectId,
            provider_identity: &str,
            key_id: &str,
            grant: &SecretValue,
            effect_key: Option<&DerivedOpKey>,
            is_current: &(dyn Fn() -> bool + Send + Sync),
        ) -> Result<String, CredentialFailure> {
            assert_eq!(owner.as_str(), OWNER);
            assert!(is_digest(provider_identity));
            assert_eq!(key_id, "fixture-key");
            assert_eq!(grant.expose(), GRANT);
            assert!(effect_key.is_some());
            assert!(is_current());
            Ok(self.0.into())
        }
    }

    let peer = Peer::start().await;
    let issuer = issuer(&peer);
    let owner = SubjectId::new(OWNER);
    let target = CredentialTarget::Key {
        provider_identity: issuer.provider_identity(),
        provider_key_id: "fixture-key".into(),
    };
    let key = DeterministicKeyTree::new("sandbox-fixture", "retire", 7).compensation_effect_key(
        CompensationDebtKind::CredentialRevoke,
        "revoke",
        "fixture-key",
    );
    let valid = ExactReceipt(concat!(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
    let invalid = ExactReceipt("unverified-response");
    for (port, failure) in [
        (
            None,
            Some(CredentialFailure::Retry(AttemptError::ProofUnavailable)),
        ),
        (
            Some(&invalid as &dyn ExactKeyRetirement),
            Some(CredentialFailure::Permanent(
                AttemptError::AuthorityMismatch,
            )),
        ),
        (Some(&valid as &dyn ExactKeyRetirement), None),
    ] {
        let outcome = CredentialRetirement {
            issuer: &issuer,
            grants: &Grants,
            exact_keys: port,
        }
        .retire_credential(&owner, &target, Some(&key), &|| true)
        .await;
        if let Some(failure) = failure {
            assert_eq!(outcome, Err(failure));
        } else {
            assert!(is_digest(&outcome.unwrap()));
        }
    }
    assert_eq!(peer.count(), 0);
}
