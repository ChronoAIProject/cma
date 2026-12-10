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
            settlement: CredentialSettlement::Receipts,
        }
        .retire_credential(&SubjectId::new(OWNER), &target, key.as_ref(), &|| {
            custody.load(Ordering::SeqCst)
        })
        .await
    })
}

fn retire_mint(
    issuer: &Arc<KeyIssuer>,
    digest: &str,
) -> JoinHandle<Result<String, CredentialFailure>> {
    retire(
        issuer.clone(),
        target(issuer, MINT, digest.into()),
        current(),
        None,
    )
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

type MintIdentity = (String, String, String);

enum Issuance {
    Active(Value),
    Retired(Value),
}

/// Holds the original POST while the issuer records its exact retirement.
pub(crate) struct HeldMint {
    exchange: Option<Exchange>,
    identity: MintIdentity,
    authorization: axum::http::HeaderValue,
    ledger: std::collections::BTreeMap<MintIdentity, Issuance>,
}

impl HeldMint {
    pub(crate) fn new(exchange: Exchange, operation: &str, owner: &str, digest: &str) -> Self {
        assert_eq!(exchange.method, Method::POST);
        assert_eq!(exchange.uri.path(), "/api/v1/api-keys");
        assert_eq!(format!("{:x}", Sha256::digest(&exchange.body)), digest);
        Self {
            identity: (operation.into(), owner.into(), digest.into()),
            authorization: exchange.headers[header::AUTHORIZATION].clone(),
            exchange: Some(exchange),
            ledger: Default::default(),
        }
    }

    pub(crate) fn seal(&mut self, lookup: Exchange) -> Value {
        let (operation, owner, digest) = &self.identity;
        self.ledger.entry(self.identity.clone()).or_insert_with(|| {
            let mut proof = receipt(operation, digest, false);
            proof["owner"] = json!(owner);
            Issuance::Retired(proof)
        });
        self.replay(lookup)
    }

    pub(crate) fn replay(&self, lookup: Exchange) -> Value {
        let (operation, _, digest) = &self.identity;
        assert_eq!(lookup.method, Method::GET);
        assert_eq!(
            lookup.uri.path(),
            format!("/api/v1/api-key-issuances/{operation}/retirement")
        );
        assert_eq!(
            lookup.uri.query(),
            Some(format!("request_sha256={digest}").as_str())
        );
        assert_eq!(lookup.headers[header::AUTHORIZATION], self.authorization);
        let Issuance::Retired(proof) = &self.ledger[&self.identity] else {
            panic!("retirement lookup requires a terminal issuer receipt");
        };
        lookup.json(proof.clone());
        proof.clone()
    }

    pub(crate) fn release(&mut self) -> usize {
        let exchange = self
            .exchange
            .take()
            .expect("the original POST releases once");
        if self.ledger.contains_key(&self.identity) {
            exchange.respond(409, "mint was retired by the issuer");
        } else {
            let request: Value = serde_json::from_slice(&exchange.body).unwrap();
            let key = json!({
                "id":"fixture-provider-key", "full_key":"fixture-issued-value",
                "state_version":7, "name":request["name"], "scopes":request["scopes"],
                "allowed_service_ids":request["allowed_service_ids"],
                "allowed_node_ids":request["allowed_node_ids"],
                "allow_all_services":false, "allow_all_nodes":false,
                "allow_auto_connected_services":false
            });
            let row = json!({ "id": key["id"], "name": key["name"] });
            self.ledger
                .insert(self.identity.clone(), Issuance::Active(row));
            exchange.respond(201, key.to_string());
        }
        self.active().count()
    }

    fn active(&self) -> impl Iterator<Item = &Value> {
        self.ledger.values().filter_map(|entry| match entry {
            Issuance::Active(row) => Some(row),
            Issuance::Retired(_) => None,
        })
    }

    fn list(&self, request: Exchange) {
        assert_eq!(request.method, Method::GET);
        assert_eq!(request.uri.path(), "/api/v1/api-keys");
        assert_eq!(request.headers[header::AUTHORIZATION], self.authorization);
        request.json(json!(self.active().collect::<Vec<_>>()));
    }
}

#[tokio::test]
async fn d2_outbox_revoked_and_no_issuance_settle() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let digest = "a".repeat(64);
    let mut ids = Vec::new();
    for revoked in [true, false] {
        let task = retire_mint(&issuer, &digest);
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
        let task = retire_mint(&issuer, &digest);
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
        let task = retire_mint(&issuer, &digest);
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
    for seal in [false, true] {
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
        services
            .json(json!([{"id":"fixture-service","slug":"chrono-llm-public","is_active":true}]));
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

        if seal {
            let attempt = retire_mint(&issuer, &digest);
            let proof = held.seal(peer.next().await);
            let settled = finish(attempt).await.unwrap();
            held.release();
            assert_eq!(finish(mint).await.unwrap_err().http_status, Some(409));
            let replay = retire_mint(&issuer, &digest);
            assert_eq!(held.replay(peer.next().await), proof);
            assert_eq!(finish(replay).await.unwrap(), settled);
            assert_eq!(
                peer.count_route("GET", "/api/v1/api-key-issuances/original-mint/retirement"),
                2
            );
        } else {
            held.release();
            let issued = finish(mint).await.unwrap();
            assert_eq!(issued.id, "fixture-provider-key");
            assert_eq!(issued.value.expose(), "fixture-issued-value");
        }

        let inventory = tokio::spawn(async move { issuer.owned_keys(GRANT).await });
        held.list(peer.next().await);
        let active = finish(inventory).await.unwrap();
        if seal {
            assert!(active.is_empty());
        } else {
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].id, "fixture-provider-key");
            assert_eq!(active[0].credential_id, MINT);
        }
        assert_eq!(peer.count_route("POST", "/api/v1/api-keys"), 1);
    }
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
    struct Port(ExactKeyReceipt, std::sync::atomic::AtomicUsize);

    #[async_trait::async_trait]
    impl ExactKeyRetirement for Port {
        async fn revoke_with_receipt(
            &self,
            owner: &SubjectId,
            provider: &str,
            key: &str,
            grant: &SecretValue,
            effect: Option<&DerivedOpKey>,
            is_current: &(dyn Fn() -> bool + Send + Sync),
        ) -> Result<ExactKeyReceipt, CredentialFailure> {
            self.1.fetch_add(1, Ordering::SeqCst);
            assert_eq!(owner.as_str(), OWNER);
            assert!(is_digest(provider));
            assert_eq!(key, "fixture-key");
            assert_eq!(grant.expose(), GRANT);
            assert!(effect.is_some() && is_current());
            Ok(self.0.clone())
        }
    }

    let peer = Peer::start().await;
    let issuer = issuer(&peer);
    let owner = SubjectId::new(OWNER);
    let provider_identity = issuer.provider_identity();
    let target = CredentialTarget::Key {
        provider_identity: provider_identity.clone(),
        provider_key_id: "fixture-key".into(),
    };
    let key = DeterministicKeyTree::new("sandbox-fixture", "retire", 7).compensation_effect_key(
        CompensationDebtKind::CredentialRevoke,
        "revoke",
        "fixture-key",
    );
    let valid = ExactKeyReceipt {
        provider_identity: provider_identity.clone(),
        owner: owner.clone(),
        key_id: "fixture-key".into(),
        receipt_id: "fixture-revocation-receipt".into(),
        revision: 7,
        disposition: ExactKeyDisposition::Revoked,
    };

    let unavailable = Err(CredentialFailure::Retry(AttemptError::ProofUnavailable));
    let mismatch = Err(CredentialFailure::Permanent(
        AttemptError::AuthorityMismatch,
    ));
    let retire = async |port: Option<&dyn ExactKeyRetirement>, target: &CredentialTarget| {
        CredentialRetirement {
            issuer: &issuer,
            grants: &Grants,
            exact_keys: port,
            settlement: CredentialSettlement::Receipts,
        }
        .retire_credential(&owner, target, Some(&key), &|| true)
        .await
    };
    let port = Port(valid.clone(), 0.into());
    for (source, digit) in [("supplied", "a"), ("binding", "b")] {
        let reserved = CredentialTarget::Key {
            provider_identity: provider_identity.clone(),
            provider_key_id: format!("provided-{}", digit.repeat(64)),
        };
        assert_eq!(
            retire(Some(&port), &reserved).await,
            mismatch,
            "{source} custody"
        );
    }
    assert_eq!(port.1.load(Ordering::SeqCst), 0);
    assert_eq!(retire(None, &target).await, unavailable);

    let mut port = port;
    for receipt in [
        ExactKeyReceipt {
            provider_identity: "other-provider".into(),
            ..valid.clone()
        },
        ExactKeyReceipt {
            owner: SubjectId::new("foreign-owner"),
            ..valid.clone()
        },
        ExactKeyReceipt {
            key_id: "other-key".into(),
            ..valid.clone()
        },
        ExactKeyReceipt {
            receipt_id: String::new(),
            ..valid.clone()
        },
        ExactKeyReceipt {
            revision: 0,
            ..valid.clone()
        },
    ] {
        port.0 = receipt;
        assert_eq!(retire(Some(&port), &target).await, mismatch);
    }
    port.0 = ExactKeyReceipt {
        disposition: ExactKeyDisposition::Pending,
        ..valid.clone()
    };
    assert_eq!(retire(Some(&port), &target).await, unavailable);
    port.0 = valid;
    assert!(is_digest(&retire(Some(&port), &target).await.unwrap()));
    assert_eq!(port.1.load(Ordering::SeqCst), 7);
    assert_eq!(peer.count(), 0);
}
