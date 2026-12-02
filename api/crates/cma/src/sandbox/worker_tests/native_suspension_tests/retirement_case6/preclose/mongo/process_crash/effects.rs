//! Replay the deceased Manager's original debts through the live Outbox worker.
use super::{retirement_snapshot, BOUND, ORIGINAL_MINT};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::auth::{keys::KeyIssuer, persistence::SecretValue};
use crate::config::GatewayConfig;
use crate::dependency_test_support::Peer;
use crate::gateway::{
    unbind::{ConnectionCustody, UnbindFailure},
    GatewayBots,
};
use crate::outbox::home::HomeRelease;
use crate::outbox::worker::{
    ChannelDebtAuthority, ChannelEffects, CredentialEffects, OutboxDependencies, OutboxWorker,
    QualifiedChannelDebt, QualifiedChannelTarget,
};
use crate::sandbox::OwnerTokenSource;
use crate::store::{
    outbox_debts::{DebtCandidate, UnbindTarget},
    MongoSandboxStore,
};
use crate::worker_supervision::Workers;
use axum::http::{header, Method};
use layer2_core::{
    resource_access::ResourceOwner, sandbox::Sandbox, CompensationDebtKind, SubjectId,
};
use mongodb::bson::{doc, DateTime, Document};
use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::{watch, Notify};

pub(super) const MINT_DIGEST: &str =
    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const GRANT: &str = "synthetic-retirement-grant";

pub(super) fn fixture_issuer(peer: &Peer) -> Arc<KeyIssuer> {
    Arc::new(KeyIssuer::new(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .unwrap(),
        &peer.origin,
        "test",
    ))
}

struct Grants {
    owner: SubjectId,
    attempted: AtomicBool,
    authorized: watch::Receiver<bool>,
}

#[async_trait::async_trait]
impl OwnerTokenSource for Grants {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        assert_eq!(owner, &self.owner);
        if !self.attempted.swap(true, Ordering::AcqRel) {
            return Ok(None);
        }
        self.authorized
            .clone()
            .wait_for(|authorized| *authorized)
            .await
            .map_err(|error| error.to_string())?;
        Ok(Some(SecretValue::new(GRANT.into())))
    }
}

struct RecordedChannel {
    owner: SubjectId,
    original: UnbindTarget,
}

#[async_trait::async_trait]
impl ChannelDebtAuthority for RecordedChannel {
    async fn qualify(
        &self,
        debt: &DebtCandidate,
        targets: &[UnbindTarget],
        after_version_conflict: bool,
    ) -> Result<QualifiedChannelDebt, UnbindFailure> {
        assert!(!after_version_conflict);
        assert_eq!(debt.owner_id, self.owner);
        assert_eq!(targets, std::slice::from_ref(&self.original));
        Ok(QualifiedChannelDebt {
            owner: ResourceOwner::Person {
                subject: self.owner.clone(),
            },
            grant: SecretValue::new(GRANT.into()),
            targets: vec![QualifiedChannelTarget {
                original: self.original.clone(),
                connection: ConnectionCustody::Exclusive,
                requalified: None,
            }],
        })
    }
}

pub(super) async fn replay(
    peer: &mut Peer,
    issuer: Arc<KeyIssuer>,
    database: &mongodb::Database,
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    channel: &UnbindTarget,
    home_release: HomeRelease,
) {
    let origin = &peer.origin;
    let gateway = GatewayBots::new(
        &GatewayConfig {
            base_url: origin.clone(),
            public_url: origin.clone(),
            public_api_url: origin.clone(),
            public_api_aliases: Vec::new(),
            binding_preparation_enabled: false,
            conversation_reset_enabled: false,
        },
        cma_am_auth::auth::test_support::contract_auth(origin),
        origin,
        "test",
    )
    .unwrap();
    let (shutdown, signal) = watch::channel(false);
    let (authorize, authorized) = watch::channel(false);
    let wake = Arc::new(Notify::new());
    let retirement_wake = Arc::new(Notify::new());
    let debts = database.collection::<Document>("outbox_debts");
    let filter = doc! {
        "sandbox_id": sandbox.id.as_str(),
        "kind": CompensationDebtKind::CredentialRevoke.as_str(),
    };
    let original = debts.find_one(filter.clone()).await.unwrap().unwrap();
    let worker = OutboxWorker::spawn(
        OutboxDependencies {
            store: store.outbox_debts(),
            routing: DispatchRouting::fixture(),
            wake: wake.clone(),
            retirement_wake: retirement_wake.clone(),
            activity: Workers::new().get("outbox"),
            credentials: Some(CredentialEffects {
                issuer,
                grants: Arc::new(Grants {
                    owner: sandbox.owner.clone(),
                    attempted: AtomicBool::new(false),
                    authorized,
                }),
                exact_keys: None,
            }),
            channels: Some(ChannelEffects {
                gateway,
                authority: Arc::new(RecordedChannel {
                    owner: sandbox.owner.clone(),
                    original: channel.clone(),
                }),
            }),
            home_release,
        },
        signal,
    );
    let retry = tokio::time::timeout(BOUND, async {
        let filter = doc! {
            "_id": original.get_str("_id").unwrap(),
            "status": "pending",
            "last_error": "reauthorization_required",
        };
        loop {
            if let Some(row) = debts.find_one(filter.clone()).await.unwrap() {
                break row;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("missing owner authority must durably defer the original credential debt");
    for field in ["_id", "op_id", "op_fence", "payload"] {
        assert_eq!(retry.get(field), original.get(field), "debt field {field}");
    }
    assert_eq!(retry.get_i64("attempts").unwrap(), 1);
    let due = retry.get_i64("next_attempt_at_ms").unwrap();
    assert!(due > original.get_i64("next_attempt_at_ms").unwrap());
    let mint_path = format!("/api/v1/api-key-issuances/{ORIGINAL_MINT}/retirement");
    assert_eq!(peer.count_route("GET", &mint_path), 0);
    // Restore the owner's grant without changing the stored retry deadline.
    authorize.send(true).unwrap();
    let remaining = due
        .saturating_sub(DateTime::now().timestamp_millis())
        .max(0);
    tokio::time::timeout(
        BOUND,
        tokio::time::sleep(Duration::from_millis(remaining.try_into().unwrap())),
    )
    .await
    .expect("the first credential retry must become due within the fixture bound");
    wake.notify_one();
    prove_remote_effects(peer, sandbox, channel).await;
    tokio::time::timeout(BOUND, async {
        loop {
            let observed = retirement_snapshot(database, sandbox).await;
            if observed.debts.len() == 3
                && observed
                    .debts
                    .iter()
                    .all(|row| row.get_str("status").ok() == Some("settled"))
            {
                break;
            }
            retirement_wake.notified().await;
        }
    })
    .await
    .expect("the successor must settle each original debt");
    let credential = debts.find_one(filter).await.unwrap().unwrap();
    assert_eq!(credential.get_str("status").unwrap(), "settled");
    assert_eq!(credential.get_i64("attempts").unwrap(), 2);
    shutdown.send(true).unwrap();
    tokio::time::timeout(BOUND, worker)
        .await
        .expect("the Outbox worker must stop")
        .unwrap();
    assert_eq!(peer.count(), 3);
}

async fn prove_remote_effects(peer: &mut Peer, sandbox: &Sandbox, channel: &UnbindTarget) {
    let mint_path = format!("/api/v1/api-key-issuances/{ORIGINAL_MINT}/retirement");
    let channel_path = format!("/v1/channels/{}", channel.channel_id);
    let connection_path = format!("/v1/channel-connections/{}", channel.connection_ref);
    let mut unseen = BTreeSet::from([
        mint_path.as_str(),
        channel_path.as_str(),
        connection_path.as_str(),
    ]);
    for _ in 0..3 {
        let request = peer.next().await;
        assert!(unseen.remove(request.uri.path()));
        assert_eq!(
            request.headers[header::AUTHORIZATION],
            format!("Bearer {GRANT}")
        );
        assert!(request.body.is_empty());
        if request.uri.path() == mint_path {
            assert_eq!(request.method, Method::GET);
            assert_eq!(
                request.uri.query(),
                Some(format!("request_sha256={MINT_DIGEST}").as_str())
            );
            request.json(serde_json::json!({
                "operation_id": ORIGINAL_MINT,
                "owner": sandbox.owner.as_str(),
                "request_sha256": MINT_DIGEST,
                "receipt_id": "fixture-original-revocation",
                "revision": 1,
                "state": "revoked",
                "key_id": "fixture-original-key",
            }));
        } else {
            assert_eq!(request.method, Method::DELETE);
            if request.uri.path() == channel_path {
                assert_eq!(
                    request.uri.query(),
                    Some(format!("expected_version={}", channel.version).as_str())
                );
            } else {
                assert!(request.uri.query().is_none());
            }
            request.respond_with_headers(204, &[("cmaeg-protocol-version", "1")]);
        }
    }
    assert!(unseen.is_empty());
}
