//! Direct revocation settles only after the owner's complete key listing
//! proves the exact keys are gone. Receipt settlement never takes this path.

use super::*;
use crate::dependency_test_support::{finish, Exchange, Peer};
use axum::http::{header, Method};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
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

fn direct_effects(
    issuer: &Arc<KeyIssuer>,
    settlement: CredentialSettlement,
) -> super::super::worker::CredentialEffects {
    super::super::worker::CredentialEffects {
        issuer: issuer.clone(),
        grants: Arc::new(Grants),
        exact_keys: None,
        settlement,
        reauthorization_recovery: false,
    }
}

struct TestClock {
    now_ms: Arc<AtomicI64>,
    reads: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl QuiescenceClock for TestClock {
    async fn server_time_ms(&self) -> Result<i64, CredentialFailure> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.now_ms.load(Ordering::SeqCst))
    }
}

struct FailingClock;

#[async_trait::async_trait]
impl QuiescenceClock for FailingClock {
    async fn server_time_ms(&self) -> Result<i64, CredentialFailure> {
        Err(CredentialFailure::Retry(AttemptError::Unavailable))
    }
}

fn deliver_direct(
    issuer: &Arc<KeyIssuer>,
    settlement: CredentialSettlement,
    anchor_ms: Option<i64>,
    authority: Option<SealedCredentialAuthority>,
    targets: Vec<CredentialTarget>,
    clock: Arc<AtomicI64>,
    clock_reads: Arc<AtomicUsize>,
) -> JoinHandle<Result<AttemptResult, CredentialFailure>> {
    let effects = direct_effects(issuer, settlement);
    let clock = TestClock {
        now_ms: clock,
        reads: clock_reads,
    };
    tokio::spawn(async move {
        deliver_targets(
            &effects,
            DeliverContext {
                owner_id: &SubjectId::new(OWNER),
                mint_quiescence_anchor_ms: anchor_ms,
                schedule: QuiescenceSchedule::default(),
                authority: authority.as_ref(),
                targets: &targets,
                qualified: None,
            },
            |_| None,
            &|| true,
            &clock,
        )
        .await
    })
}

fn linked_authority(
    mint_target: CredentialTarget,
    key_target: CredentialTarget,
    mint_op_id: &str,
    request_digest: &str,
    generation: u64,
    key_issuance: Option<crate::store::outbox_debts::SealedCredentialIssuance>,
) -> SealedCredentialAuthority {
    use crate::store::outbox_debts::{SealedCredentialIssuance, SealedCredentialTargetAuthority};
    SealedCredentialAuthority {
        owner_id: SubjectId::new(OWNER),
        sandbox_id: layer2_core::SandboxId("fixture-sandbox".into()),
        targets: vec![
            SealedCredentialTargetAuthority {
                target: mint_target,
                issuance: Some(SealedCredentialIssuance {
                    mint_op_id: mint_op_id.into(),
                    request_digest: request_digest.into(),
                    generation,
                }),
                connection_ref: None,
                original_grant: None,
            },
            SealedCredentialTargetAuthority {
                target: key_target,
                issuance: key_issuance,
                connection_ref: None,
                original_grant: None,
            },
        ],
    }
}

#[tokio::test]
async fn direct_mint_empty_listing_before_quiescence_defers_instead_of_settling() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let anchor_ms = 1_700_000_000_000_i64;
    let quiesce_at_ms = anchor_ms + DIRECT_MINT_QUIESCENCE_MS;
    assert_eq!(DIRECT_MINT_QUIESCENCE_MS, 20_000);

    for now_ms in [anchor_ms + 900, quiesce_at_ms - 1] {
        let clock = Arc::new(AtomicI64::new(now_ms));
        let reads = Arc::new(AtomicUsize::new(0));
        let task = deliver_direct(
            &issuer,
            CredentialSettlement::DirectRevocation,
            Some(anchor_ms),
            None,
            vec![mint(&issuer, MINT)],
            clock,
            reads.clone(),
        );
        listing(peer.next().await, &[]);
        listing(peer.next().await, &[]);
        assert_eq!(
            finish(task).await,
            Ok(AttemptResult::DeferMintQuiescence {
                next_attempt_at_ms: quiesce_at_ms,
                anchor_ms: None,
            })
        );
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        0
    );
}

#[tokio::test]
async fn direct_mint_clock_crossing_quiescence_during_empty_read_still_defers() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let anchor_ms = 1_700_000_050_000_i64;
    let quiesce_at_ms = anchor_ms + DIRECT_MINT_QUIESCENCE_MS;
    let clock = Arc::new(AtomicI64::new(quiesce_at_ms - 5));
    let reads = Arc::new(AtomicUsize::new(0));

    let task = deliver_direct(
        &issuer,
        CredentialSettlement::DirectRevocation,
        Some(anchor_ms),
        None,
        vec![mint(&issuer, MINT)],
        clock.clone(),
        reads.clone(),
    );
    // Advance clock past quiesce_at_ms WHILE the first inventory GET is in flight.
    // Because server_time_ms is sampled BEFORE the read, empty inventory MUST still defer.
    let first_get = peer.next().await;
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    clock.store(quiesce_at_ms + 500, Ordering::SeqCst);
    listing(first_get, &[]);
    listing(peer.next().await, &[]);
    assert_eq!(
        finish(task).await,
        Ok(AttemptResult::DeferMintQuiescence {
            next_attempt_at_ms: quiesce_at_ms,
            anchor_ms: None,
        })
    );
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn direct_mint_late_key_appearing_before_quiescence_is_revoked_on_deferred_retry() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let anchor_ms = 1_700_000_100_000_i64;
    let quiesce_at_ms = anchor_ms + DIRECT_MINT_QUIESCENCE_MS;
    let clock = Arc::new(AtomicI64::new(anchor_ms + 900));
    let reads = Arc::new(AtomicUsize::new(0));

    // Attempt 1 at t+0.9s sees an empty inventory because the delayed POST has
    // not committed on the provider yet; it defers cleanly to quiesce_at_ms.
    let attempt1 = deliver_direct(
        &issuer,
        CredentialSettlement::DirectRevocation,
        Some(anchor_ms),
        None,
        vec![mint(&issuer, MINT)],
        clock.clone(),
        reads.clone(),
    );
    listing(peer.next().await, &[]);
    listing(peer.next().await, &[]);
    assert_eq!(
        finish(attempt1).await,
        Ok(AttemptResult::DeferMintQuiescence {
            next_attempt_at_ms: quiesce_at_ms,
            anchor_ms: None,
        })
    );
    assert_eq!(reads.load(Ordering::SeqCst), 1);

    // The delayed POST commits at t+3.3s. On the deferred retry at quiesce_at_ms,
    // the late key is discovered, revoked, confirmed absent, and settled.
    clock.store(quiesce_at_ms, Ordering::SeqCst);
    let issued = issued_name(MINT);
    let attempt2 = deliver_direct(
        &issuer,
        CredentialSettlement::DirectRevocation,
        Some(anchor_ms),
        None,
        vec![mint(&issuer, MINT)],
        clock,
        reads.clone(),
    );
    listing(peer.next().await, &[(KEY, &issued)]);
    let delete_req = peer.next().await;
    delete_of(&delete_req, KEY);
    delete_req.respond(204, "");
    listing(peer.next().await, &[]);
    let settled = finish(attempt2).await.unwrap();
    assert!(matches!(settled, AttemptResult::Settled { .. }));
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        1
    );
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn direct_mint_empty_listing_after_quiescence_settles_cleanly() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let anchor_ms = 1_700_000_200_000_i64;
    let quiesce_at_ms = anchor_ms + DIRECT_MINT_QUIESCENCE_MS;
    let clock = Arc::new(AtomicI64::new(quiesce_at_ms));
    let reads = Arc::new(AtomicUsize::new(0));

    let task = deliver_direct(
        &issuer,
        CredentialSettlement::DirectRevocation,
        Some(anchor_ms),
        None,
        vec![mint(&issuer, MINT)],
        clock,
        reads.clone(),
    );
    listing(peer.next().await, &[]);
    listing(peer.next().await, &[]);
    let settled = finish(task).await.unwrap();
    let AttemptResult::SettledWithLateMintWatch { watch, .. } = settled else {
        panic!("expected post-quiescence empty direct mint settlement to hand off late_mint_watch, got {settled:?}");
    };
    assert_eq!(watch.targets.len(), 1);
    assert_eq!(watch.targets[0].mint_op_id, MINT);
    assert_eq!(
        watch.targets[0].provider_identity,
        issuer.provider_identity()
    );
    assert_eq!(watch.targets[0].request_digest, "a".repeat(64));
    assert_eq!(
        watch.initial_delay_ms,
        crate::store::outbox_debts::LATE_MINT_WATCH_INITIAL_DELAY_MS
    );
    assert_eq!(
        watch.horizon_ms,
        crate::store::outbox_debts::LATE_MINT_WATCH_HORIZON_MS
    );
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn direct_mint_non_empty_listing_before_quiescence_revokes_and_settles_immediately() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let anchor_ms = 1_700_000_300_000_i64;
    let clock = Arc::new(AtomicI64::new(anchor_ms + 100));
    let reads = Arc::new(AtomicUsize::new(0));
    let issued = issued_name(MINT);

    let task = deliver_direct(
        &issuer,
        CredentialSettlement::DirectRevocation,
        Some(anchor_ms),
        None,
        vec![mint(&issuer, MINT)],
        clock,
        reads.clone(),
    );
    listing(peer.next().await, &[(KEY, &issued)]);
    let delete_req = peer.next().await;
    delete_of(&delete_req, KEY);
    delete_req.respond(204, "");
    listing(peer.next().await, &[]);
    let settled = finish(task).await.unwrap();
    assert!(matches!(settled, AttemptResult::Settled { .. }));
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        1
    );
}

#[tokio::test]
async fn direct_mint_unrelated_same_provider_key_revokes_key_immediately_without_bypassing_mint_quiescence(
) {
    use crate::store::outbox_debts::SealedCredentialIssuance;

    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let anchor_ms = 1_700_000_400_000_i64;
    let quiesce_at_ms = anchor_ms + DIRECT_MINT_QUIESCENCE_MS;
    let mint_target = mint(&issuer, MINT);
    let key_target = key(&issuer);

    // Case 1: Same provider_identity with NO sealed authority linkage -> Key is
    // revoked immediately, Mint still defers for full quiescence.
    // Case 2: Sealed authority binds Key to an OLDER generation/operation -> Key
    // is still revoked immediately, Mint STILL defers for full quiescence.
    let older_gen_authority = linked_authority(
        mint_target.clone(),
        key_target.clone(),
        MINT,
        &"a".repeat(64),
        2,
        Some(SealedCredentialIssuance {
            mint_op_id: "older-mint-gen1".into(),
            request_digest: "b".repeat(64),
            generation: 1,
        }),
    );

    for (idx, authority) in [None, Some(older_gen_authority)].into_iter().enumerate() {
        let clock = Arc::new(AtomicI64::new(anchor_ms + 100));
        let reads = Arc::new(AtomicUsize::new(0));
        let task = deliver_direct(
            &issuer,
            CredentialSettlement::DirectRevocation,
            Some(anchor_ms),
            authority,
            vec![mint_target.clone(), key_target.clone()],
            clock,
            reads.clone(),
        );
        // Mint runs first and observes empty listing (defers), then Key STILL runs immediately.
        listing(peer.next().await, &[]);
        listing(peer.next().await, &[]);
        let delete_req = peer.next().await;
        delete_of(&delete_req, KEY);
        delete_req.respond(204, "");
        listing(peer.next().await, &[]);
        assert_eq!(
            finish(task).await,
            Ok(AttemptResult::DeferMintQuiescence {
                next_attempt_at_ms: quiesce_at_ms,
                anchor_ms: None,
            })
        );
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(
            peer.count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
            idx + 1
        );
    }
}

#[tokio::test]
async fn direct_mint_operation_linked_key_settles_with_zero_quiescence_delay() {
    use crate::store::outbox_debts::SealedCredentialIssuance;

    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let anchor_ms = 1_700_000_450_000_i64;
    let clock = Arc::new(AtomicI64::new(anchor_ms + 100));
    let reads = Arc::new(AtomicUsize::new(0));
    let mint_target = mint(&issuer, MINT);
    let key_target = key(&issuer);
    let authority = linked_authority(
        mint_target.clone(),
        key_target.clone(),
        MINT,
        &"a".repeat(64),
        1,
        Some(SealedCredentialIssuance {
            mint_op_id: MINT.into(),
            request_digest: "a".repeat(64),
            generation: 1,
        }),
    );

    // Operation-specific durable linkage proves Key was issued by this exact Mint:
    // settles immediately without 20s wait or clock reads.
    let task = deliver_direct(
        &issuer,
        CredentialSettlement::DirectRevocation,
        Some(anchor_ms),
        Some(authority),
        vec![mint_target, key_target],
        clock.clone(),
        reads.clone(),
    );
    listing(peer.next().await, &[]);
    listing(peer.next().await, &[]);
    let delete_req = peer.next().await;
    delete_of(&delete_req, KEY);
    delete_req.respond(404, "");
    listing(peer.next().await, &[]);
    assert!(matches!(
        finish(task).await.unwrap(),
        AttemptResult::Settled { .. }
    ));

    // Key-only target also settles immediately with 0 clock reads.
    let task = deliver_direct(
        &issuer,
        CredentialSettlement::DirectRevocation,
        Some(anchor_ms),
        None,
        vec![key(&issuer)],
        clock,
        reads.clone(),
    );
    let delete_req = peer.next().await;
    delete_of(&delete_req, KEY);
    delete_req.respond(404, "");
    listing(peer.next().await, &[]);
    assert!(matches!(
        finish(task).await.unwrap(),
        AttemptResult::Settled { .. }
    ));
    assert_eq!(reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn direct_mint_missing_anchor_defers_from_pre_read_and_persists_anchor() {
    let mut peer = Peer::start().await;
    let issuer = issuer(&peer);
    let first_read_ms = 1_700_000_480_000_i64;
    let quiesce_at_ms = first_read_ms + DIRECT_MINT_QUIESCENCE_MS;
    let clock = Arc::new(AtomicI64::new(first_read_ms));
    let reads = Arc::new(AtomicUsize::new(0));

    // Legacy/migrated row without pending_activated_at_ms anchors conservatively
    // to pre_read_ms and returns anchor_ms=Some(first_read_ms) to persist durably.
    let attempt1 = deliver_direct(
        &issuer,
        CredentialSettlement::DirectRevocation,
        None,
        None,
        vec![mint(&issuer, MINT)],
        clock.clone(),
        reads.clone(),
    );
    listing(peer.next().await, &[]);
    listing(peer.next().await, &[]);
    assert_eq!(
        finish(attempt1).await,
        Ok(AttemptResult::DeferMintQuiescence {
            next_attempt_at_ms: quiesce_at_ms,
            anchor_ms: Some(first_read_ms),
        })
    );

    // Once persisted, the scheduled retry at quiesce_at_ms settles cleanly.
    clock.store(quiesce_at_ms, Ordering::SeqCst);
    let attempt2 = deliver_direct(
        &issuer,
        CredentialSettlement::DirectRevocation,
        Some(first_read_ms),
        None,
        vec![mint(&issuer, MINT)],
        clock,
        reads,
    );
    listing(peer.next().await, &[]);
    listing(peer.next().await, &[]);
    assert!(matches!(
        finish(attempt2).await.unwrap(),
        AttemptResult::SettledWithLateMintWatch { .. }
    ));
}

#[test]
fn late_mint_patrol_backoff_schedule_is_bounded_15s_to_600s() {
    use super::super::late_mint_patrol::patrol_backoff_ms;
    assert_eq!(patrol_backoff_ms(0), 15_000);
    assert_eq!(patrol_backoff_ms(1), 30_000);
    assert_eq!(patrol_backoff_ms(2), 60_000);
    assert_eq!(patrol_backoff_ms(3), 120_000);
    assert_eq!(patrol_backoff_ms(4), 300_000);
    assert_eq!(patrol_backoff_ms(5), 600_000);
    assert_eq!(patrol_backoff_ms(99), 600_000);
}

#[tokio::test]
async fn direct_mint_clock_error_fails_closed_without_settling() {
    let peer = Peer::start().await;
    let issuer = issuer(&peer);
    let effects = direct_effects(&issuer, CredentialSettlement::DirectRevocation);
    let targets = vec![mint(&issuer, MINT)];
    let task = tokio::spawn(async move {
        deliver_targets(
            &effects,
            DeliverContext {
                owner_id: &SubjectId::new(OWNER),
                mint_quiescence_anchor_ms: Some(1_700_000_500_000),
                schedule: QuiescenceSchedule::default(),
                authority: None,
                targets: &targets,
                qualified: None,
            },
            |_| None,
            &|| true,
            &FailingClock,
        )
        .await
    });
    assert_eq!(
        finish(task).await,
        Err(CredentialFailure::Retry(AttemptError::Unavailable))
    );
    assert_eq!(peer.count(), 0);
}
