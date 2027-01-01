use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::outbox::credential::CredentialSettlement;
use crate::outbox::home::{
    HomeRelease, HomeReleaseFailure, HomeRetirementAuthority, RecoveredHome,
};
use crate::outbox::worker::{CredentialEffects, OutboxDependencies, OutboxWorker};
use crate::store::outbox_debts::{ClaimToken, HomeReleaseTarget};
use crate::worker_supervision::Workers;
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use tokio::sync::{watch, Notify};

struct NoHomeEffects;

#[async_trait::async_trait]
impl HomeRetirementAuthority for NoHomeEffects {
    async fn fence_allocator(
        &self,
        _: &DebtCandidate,
        _: &HomeReleaseTarget,
        _: &str,
        _: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<(), HomeReleaseFailure> {
        panic!("credential fixture cannot authorize a home effect")
    }

    async fn recover_migrated(
        &self,
        _: &DebtCandidate,
        _: &Document,
    ) -> Result<RecoveredHome, HomeReleaseFailure> {
        panic!("credential fixture cannot recover a home")
    }

    async fn checkpoint_cleanup(
        &self,
        _: &ClaimToken,
        _: &str,
        _: &NativePoolCleanup,
        _: &NativePoolCleanup,
    ) -> Result<NativePoolCleanup, HomeReleaseFailure> {
        panic!("credential fixture cannot checkpoint home cleanup")
    }
}

pub(in crate::store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests)
struct RunningOutbox
{
    shutdown: watch::Sender<bool>,
    worker: tokio::task::JoinHandle<()>,
}

impl RunningOutbox {
    pub(in crate::store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests) fn start(
        fixture: &Fixture,
        store: &MongoSandboxStore,
        exact_keys: Option<Arc<dyn ExactKeyRetirement>>,
    ) -> Self {
        Self::start_with_credentials(
            store,
            CredentialEffects {
                issuer: fixture.issuer.clone(),
                grants: Arc::new(Tokens),
                exact_keys,
                settlement: CredentialSettlement::Receipts,
                reauthorization_recovery: true,
            },
        )
    }

    pub(in crate::store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests) fn start_direct(
        issuer: Arc<KeyIssuer>,
        store: &MongoSandboxStore,
        grants: Arc<dyn OwnerTokenSource>,
    ) -> Self {
        Self::start_with_credentials(
            store,
            CredentialEffects {
                issuer,
                grants,
                exact_keys: None,
                settlement: CredentialSettlement::DirectRevocation,
                reauthorization_recovery: true,
            },
        )
    }

    fn start_with_credentials(store: &MongoSandboxStore, credentials: CredentialEffects) -> Self {
        let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let (shutdown, signal) = watch::channel(false);
        let worker = OutboxWorker::spawn(
            OutboxDependencies {
                store: store.outbox_debts(),
                routing: DispatchRouting::fixture(),
                wake: Arc::new(Notify::new()),
                retirement_wake: Arc::new(Notify::new()),
                activity: Workers::new().get("outbox"),
                credentials: Some(credentials),
                channels: None,
                home_release: HomeRelease::new(Arc::new(adapter), Arc::new(NoHomeEffects)),
                pool_claim_cleanup: None,
            },
            signal,
        );
        Self { shutdown, worker }
    }

    pub(in crate::store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests) async fn stop(
        self,
    ) {
        self.shutdown.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(25), self.worker)
            .await
            .unwrap()
            .unwrap();
    }
}

pub(in crate::store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests) async fn read_debt(
    fixture: &Fixture,
    key: &str,
) -> Document {
    fixture
        .client
        .database(&fixture.name)
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
        .find_one(doc! {"_id": key})
        .await
        .unwrap()
        .unwrap()
}

pub(in crate::store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests) async fn await_debt(
    fixture: &Fixture,
    key: &str,
    condition: impl Fn(&Document) -> bool,
) -> Document {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let row = read_debt(fixture, key).await;
            if condition(&row) {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the outbox must publish the expected debt disposition")
}

pub(in crate::store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests) async fn mint_receipt_request(
    peer: &mut Peer,
    target: &CredentialTarget,
) -> Exchange {
    let CredentialTarget::Mint {
        mint_op_id,
        request_digest,
        ..
    } = target
    else {
        panic!("expected exact mint custody");
    };
    let request = tokio::time::timeout(Duration::from_secs(20), peer.next())
        .await
        .unwrap();
    assert_eq!(request.method, axum::http::Method::GET);
    assert_eq!(
        request.uri.path(),
        format!("/api/v1/api-key-issuances/{mint_op_id}/retirement")
    );
    assert_eq!(
        request.uri.query(),
        Some(format!("request_sha256={request_digest}").as_str())
    );
    request
}
