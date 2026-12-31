use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::agent_ownership::{
    acquisition_ops::AcquisitionCasOutcome,
    member_admission::{AdmittedSession, MemberPermit, MemberWriteError},
    membership_lifecycle::LifecycleCollections,
    store::{
        member_view::{check_member_pair, observe_member_page, Unobserved},
        work_discovery::{scan_agent_connection_page, scan_owned_agent_work},
        FenceRefusal, MemberWrite, MongoAgentOwnership, OwnershipSession,
    },
    HeartbeatError, Member, Membership, OwnershipError, OwnershipStore, OwnershipToken,
    PROTOCOL_VERSION,
};
use cma_operation_runner::discovery::{connection_page_read, ConnectionPageRead};
use cma_sandbox_contract::owner_protocol::{
    OwnershipFailure, OwnershipFailureReason, OwnershipPhase,
};
use cma_sandbox_domain::placement::AgentPlacementTarget;
use cma_types::{AgentId, SandboxId};
use mongodb::{
    bson::{Bson, Document},
    error::{Error, Result as MongoResult},
    options::ClientOptions,
    Client, ClientSession, Collection, Database, IndexModel,
};
use std::{
    fs::OpenOptions,
    future::{Future, IntoFuture},
    ops::{Deref, DerefMut},
    sync::Arc,
    time::Duration,
};
use tokio::time::Instant;

#[tokio::test]
async fn missing_membership_source_refuses_both_observations() {
    let ownership: Option<&'static MongoAgentOwnership<Session>> = None;
    let page = tokio::spawn(observe_member_page(ownership, 16));
    let pair = tokio::spawn(check_member_pair(ownership, "sender", "recipient"));
    assert!(matches!(page.await.unwrap(), Err(Unobserved)));
    assert_eq!(pair.await.unwrap(), Err(Unobserved));
}

#[tokio::test]
async fn discovery_read_failure_never_supplies_an_empty_page() {
    let store = unreachable_store().await;
    let agents = store.database.collection::<Document>("agents");
    let owned_agents = agents.clone();
    let owned = tokio::spawn(async move {
        scan_owned_agent_work(
            &store,
            &owned_agents,
            "member",
            "2026-01-01T00:00:00Z",
            1,
            None,
            |_, _| panic!("an unavailable membership must stop before building a page"),
            || panic!("an unavailable membership must stop before choosing an index"),
        )
        .await
    });
    let connections = tokio::spawn(async move {
        let ConnectionPageRead::Read { limit, .. } = connection_page_read(1, 9, None) else {
            panic!("a valid fleet page must read");
        };
        scan_agent_connection_page::<AgentId, Refused>(
            &agents,
            Document::new(),
            limit,
            |_| panic!("an unavailable read has no row to decode"),
            |_| panic!("an unavailable read has no continuation key"),
        )
        .await
    });
    assert!(matches!(owned.await.unwrap(), Err(Refused)));
    assert!(matches!(connections.await.unwrap(), Err(Refused)));
}

/// The driver session without the program's guard, telemetry or indexes.
struct Session(ClientSession);

impl From<ClientSession> for Session {
    fn from(session: ClientSession) -> Self {
        Self(session)
    }
}

impl Deref for Session {
    type Target = ClientSession;

    fn deref(&self) -> &ClientSession {
        &self.0
    }
}

impl DerefMut for Session {
    fn deref_mut(&mut self) -> &mut ClientSession {
        &mut self.0
    }
}

impl AdmittedSession for Session {
    type Held = Vec<MemberPermit>;

    fn hold(permits: Vec<MemberPermit>, _: &Self) -> Self::Held {
        permits
    }
}

#[derive(Debug)]
struct Refused;

impl MemberWriteError for Refused {
    fn conflict() -> Self {
        Self
    }

    fn unavailable(_: String) -> Self {
        Self
    }
}

impl OwnershipSession for Session {
    type StoreError = Refused;
    type WriteTrace = ();

    const TABLES: LifecycleCollections<'static> = LifecycleCollections {
        sandbox: "sandboxes",
        workspace: "workspaces",
        agent: "agents",
        outbox: "outbox",
    };

    async fn run<T: Send>(
        held: Option<Self::Held>,
        attempt: impl Future<Output = T> + Send,
        _: impl FnOnce(&T) -> bool + Send,
    ) -> T {
        let _held = held;
        attempt.await
    }

    async fn start(session: &mut ClientSession) -> MongoResult<()> {
        session.start_transaction().await
    }

    async fn start_with_read(session: &mut ClientSession) -> MongoResult<()> {
        session.start_transaction().await
    }

    async fn commit(session: &mut ClientSession) -> CommitResolution<Error> {
        match session.commit_transaction().await {
            Ok(()) => CommitResolution::Committed,
            Err(error) => CommitResolution::Unknown(error),
        }
    }

    async fn abort(session: &mut ClientSession) -> MongoResult<()> {
        session.abort_transaction().await
    }

    fn is_admitted_for(_: &Document, _: &str) -> bool {
        false
    }

    fn trace_write(_: MemberWrite<'_>, _: &Document) {}

    async fn observe_write<T: Send>(
        (): (),
        write: impl IntoFuture<Output = MongoResult<T>, IntoFuture: Send> + Send,
        _: impl FnOnce(&T) -> u64 + Send,
    ) -> MongoResult<T> {
        write.await
    }

    fn receiver_diagnostics_enabled() -> Result<bool, OwnershipError> {
        Ok(true)
    }

    fn require_version(_: &Document) -> Result<(), String> {
        Ok(())
    }

    fn preferred_member<'a>(
        _: &SandboxId,
        _: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError> {
        Ok(None)
    }

    async fn ensure_collections(_: &Database, _: &[&str]) -> Result<(), String> {
        Ok(())
    }

    async fn ensure_index(_: &Collection<Document>, _: IndexModel) -> MongoResult<()> {
        Ok(())
    }

    fn configure_incarnation_lock(_: &mut OpenOptions) {}

    fn observe_heartbeat_pool(_: &mut ClientOptions) {}

    fn observe_startup_error(_: &Error) {}

    fn hold_corrupt_row(_: &str, _: Option<&Bson>) {}

    fn record_acquisition(_: AcquisitionCasOutcome) {}

    fn record_fence_refusal(_: FenceRefusal) {}
}

/// Nothing listens on this address, so no call can read or write a row.
async fn unreachable_store() -> Arc<MongoAgentOwnership<Session>> {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50")
        .await
        .unwrap();
    Arc::new(MongoAgentOwnership::<Session>::open_existing(&client, "unused").unwrap())
}

fn heartbeat_end<T>(result: Result<T, HeartbeatError>) -> Option<OwnershipError> {
    match result {
        Err(HeartbeatError::Store(error)) => Some(error),
        Ok(_) | Err(HeartbeatError::Deadline) => None,
    }
}

/// An owner may only be given up on the store's word. A store that cannot be
/// reached must therefore never look like a stale owner or an empty answer.
#[tokio::test]
async fn an_unreachable_database_is_never_an_answer() {
    let store: Arc<dyn OwnershipStore> = unreachable_store().await;
    let agent = AgentId("agent-a".into());
    let token = OwnershipToken {
        agent_id: agent.clone(),
        instance_id: "member-a".into(),
        epoch: 1,
        protocol: PROTOCOL_VERSION,
    };
    let target = AgentPlacementTarget {
        agent_id: agent.clone(),
        sandbox_id: SandboxId("sandbox-a".into()),
    };
    let member = Member {
        instance_id: "member-a".into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://example.test:8080".into(),
        draining: false,
        expires_at_ms: 0,
        owned_agents: 0,
        max_owned_agents: 1,
    };
    let failure = OwnershipFailure {
        phase: OwnershipPhase::Challenge,
        reason: OwnershipFailureReason::LeaseMismatch,
        http_status: None,
        protocol: None,
        lease_ms: None,
    };
    let until = Instant::now() + Duration::from_secs(2);
    let tokens = std::slice::from_ref(&token);
    let me = token.instance_id.as_str();
    let challenge = store.clone().challenge_renewal(&token, until).unwrap();

    let ends = [
        ("register", store.register(member).await.err()),
        ("heartbeat", store.heartbeat(me, false).await.err()),
        ("drain", store.heartbeat(me, true).await.err()),
        (
            "heartbeat_until",
            heartbeat_end(store.heartbeat_until(me, until).await),
        ),
        (
            "heartbeat_sample_until",
            heartbeat_end(store.heartbeat_sample_until(me, until).await),
        ),
        (
            "heartbeat_with_readback",
            heartbeat_end(store.heartbeat_with_readback(me, until, until).await),
        ),
        ("membership", store.membership().await.err()),
        (
            "member_expiry_confirmed",
            store.member_expiry_confirmed(me).await.err(),
        ),
        ("owner", store.owner(&agent).await.err()),
        (
            "reconciliation_owners",
            store.reconciliation_owners(&[&agent]).await.err(),
        ),
        (
            "has_owner_history",
            store.has_owner_history(&agent).await.err(),
        ),
        ("acquire", store.acquire(&agent, me).await.err()),
        (
            "placement_target",
            store.placement_target(&agent).await.err(),
        ),
        (
            "acquire_target",
            store.acquire_target(&target, me).await.err(),
        ),
        (
            "reconcile_acquisition",
            store.reconcile_acquisition(&agent, me).await.err(),
        ),
        ("renew", store.renew(&token).await.err()),
        (
            "renew_for_custody",
            store.renew_for_custody(&token).await.err(),
        ),
        ("challenge_renewal", challenge.await.err()),
        ("renew_batch", store.renew_batch(tokens).await.err()),
        (
            "renew_batch_until",
            store.renew_batch_until(tokens, until).await.err(),
        ),
        (
            "observe_renewal_batch",
            store.observe_renewal_batch(tokens).await.err(),
        ),
        (
            "renew_lifecycle_leases",
            store.renew_lifecycle_leases(me, &[]).await.err(),
        ),
        ("release", store.release(&token).await.err()),
        ("check", store.check(&token).await.err()),
        (
            "live_lease_remaining_ms",
            store.live_lease_remaining_ms(&token).await.err(),
        ),
        (
            "record_receiver_failure",
            store.record_receiver_failure(&token, failure).await.err(),
        ),
    ];
    for (call, end) in ends {
        assert!(
            matches!(end, Some(OwnershipError::Unavailable(_))),
            "{call}: {end:?}"
        );
    }
}
