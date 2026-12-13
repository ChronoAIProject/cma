//! Input admission authorizes, then revalidates the same authority at its final
//! fence, before it consults idempotency. A transient failure of either
//! authorization snapshot's opening barrier is retried, so a
//! changed body still gets the typed 422 replay refusal and the same body
//! replays the original receipt; a permanent or exhausted failure is the typed
//! 503. None of them changes the durable command, order or operation records.
//!
//! Each test runs its async body on a joined, test-owned thread with an
//! explicit stack and its own current-thread runtime: the Input router and
//! request futures exceed the default 2 MiB test-thread stack, and the process
//! test stack (`RUST_MIN_STACK`) stays unchanged.
use super::rest_receipt_recovery_tests::{
    on_input_test_thread, router, router_with_access, send, Commands,
};
use super::*;
use crate::store::sandbox_mongo::TRANSACTION_ATTEMPTS;
use axum::http::StatusCode;
use layer2_core::resource_access::{
    PersonalAgentInventoryFence, PersonalAgentOrphanFence, ResourceAccessSnapshot,
    ResourceAccessStore, ResourceAccessStoreError, ResourceShare, ResourceShareStore,
    ResourceTarget, ShareMutation, ShareMutationReceipt,
};
use mongodb::error::ErrorKind;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize};

const TRANSIENT: &[&str] = &["TransientTransactionError"];
const UNCERTAIN: &[&str] = &[
    "TransientTransactionError",
    "UnknownTransactionCommitResult",
];

/// Barrier failures, their code and labels, the request body, and the typed
/// problem it must get (`None`: the original receipt replays).
type Case<'a> = (
    usize,
    i32,
    &'a [&'a str],
    &'a str,
    Option<(StatusCode, &'a str)>,
);

/// The barrier commands this client sent, and the codes of those that failed.
/// `armed` marks the moment the final-fence failpoint is armed: every barrier
/// remembers whether it started before or after it.
#[derive(Default)]
struct Barriers {
    sent: Mutex<HashSet<i32>>,
    failed: Mutex<Vec<i32>>,
    armed: AtomicBool,
    started_armed: Mutex<HashMap<i32, bool>>,
    before_arm: AtomicUsize,
    failed_armed: Mutex<Vec<bool>>,
}

/// A client bound to the application database as production binds it, so
/// every authorization transaction opens with the barrier `aggregate: 1`.
async fn production_client(name: &str, app: &str, barriers: &Arc<Barriers>) -> Client {
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    crate::store::transaction_barrier::bind(&mut options, name);
    options.app_name = Some(app.to_owned());
    let barriers = barriers.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event)
            if matches!(event.command.get("aggregate"), Some(Bson::Int32(1))) =>
        {
            let armed = barriers.armed.load(Ordering::SeqCst);
            if !armed {
                barriers.before_arm.fetch_add(1, Ordering::SeqCst);
            }
            barriers.sent.lock().unwrap().insert(event.request_id);
            barriers
                .started_armed
                .lock()
                .unwrap()
                .insert(event.request_id, armed);
        }
        CommandEvent::Failed(event)
            if barriers.sent.lock().unwrap().contains(&event.request_id) =>
        {
            let code = match event.failure.kind.as_ref() {
                ErrorKind::Command(error) => error.code,
                _ => -1,
            };
            barriers.failed.lock().unwrap().push(code);
            let armed = barriers.started_armed.lock().unwrap()[&event.request_id];
            barriers.failed_armed.lock().unwrap().push(armed);
        }
        _ => {}
    }));
    Client::with_options(options).unwrap()
}

async fn fail_barriers(admin: &Client, app: &str, times: usize, code: i32, labels: &[&str]) {
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": i32::try_from(times).unwrap()},
            "data": {
                "failCommands": ["aggregate"], "appName": app,
                "errorCode": code, "errorLabels": labels,
            },
        })
        .await
        .unwrap();
}

async fn clear_failpoint(admin: &Client) {
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
}

/// Every durable record an Input admission writes.
async fn durable(store: &MongoSandboxStore, client: &Client, name: &str) -> [Vec<Document>; 3] {
    let all = |collection: mongodb::Collection<Document>| async move {
        let mut cursor = collection
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .await
            .unwrap();
        let mut rows = Vec::new();
        while cursor.advance().await.unwrap() {
            rows.push(cursor.deserialize_current().unwrap());
        }
        rows
    };
    [
        all(store.agent_commands.clone_with_type()).await,
        all(store.agent_command_orders.clone_with_type()).await,
        all(client
            .database(name)
            .collection(crate::store::operation::OPERATIONS))
        .await,
    ]
}

/// A ready Agent behind a production-bound client, and its command ledger.
struct InputFixture {
    admin: Client,
    name: String,
    app: String,
    barriers: Arc<Barriers>,
    client: Client,
    store: Arc<MongoSandboxStore>,
    agent: Agent,
    commands: Arc<Commands>,
}

async fn input_fixture(prefix: &str) -> InputFixture {
    let (admin, name) = database(prefix).await;
    let app = format!("input-barrier-{}", uuid::Uuid::new_v4());
    let barriers = Arc::new(Barriers::default());
    let client = production_client(&name, &app, &barriers).await;
    let (store, agent, parent) = Box::pin(fixture(&name, &client)).await;
    store
        .create_workspace(ready_workspace(
            &parent,
            agent.workspace_id.as_str(),
            "project",
        ))
        .await
        .unwrap();
    let (mut worktree, _) = worktree_and_agent(&parent.id);
    worktree.id = agent.worktree_id.clone();
    worktree.workspace_id = agent.workspace_id.clone();
    worktree.agent_id = Some(agent.id.clone());
    store.create_worktree(worktree).await.unwrap();
    let store = Arc::new(store);
    let commands = Arc::new(Commands {
        inner: store.clone(),
        unavailable: AtomicBool::new(false),
        reserves: AtomicU64::new(0),
    });
    InputFixture {
        admin,
        name,
        app,
        barriers,
        client,
        store,
        agent,
        commands,
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
fn input_authorization_barrier_failures_keep_typed_replay_and_unavailable_outcomes() {
    on_input_test_thread("input-authorization-barrier", initial_authorization_barrier);
}

async fn initial_authorization_barrier() {
    let InputFixture {
        admin,
        name,
        app,
        barriers,
        client,
        store,
        agent,
        commands,
    } = Box::pin(input_fixture("rest_authorization_barrier")).await;
    let router = Box::pin(router(&client, &name, commands.clone())).await;
    let body = r#"{"text":"Inspect this."}"#;
    let accepted = Box::pin(send(&router, &agent, body)).await;
    assert_eq!(accepted, (StatusCode::ACCEPTED, json!({"queued":true})));
    let recorded = durable(&store, &client, &name).await;
    assert!(recorded.iter().all(|rows| rows.len() == 1), "{recorded:?}");

    let replay_refused = (StatusCode::UNPROCESSABLE_ENTITY, "idempotency_key_reused");
    let unavailable = (
        StatusCode::SERVICE_UNAVAILABLE,
        "resource_access_unavailable",
    );
    let cases: [Case; 6] = [
        // Authorization recovers, then idempotency refuses the changed body.
        (
            1,
            246,
            TRANSIENT,
            r#"{"text":"Different command"}"#,
            Some(replay_refused),
        ),
        (
            TRANSACTION_ATTEMPTS - 1,
            112,
            TRANSIENT,
            r#"{"text":"Different command"}"#,
            Some(replay_refused),
        ),
        // Authorization recovers, then the same body replays the original receipt.
        (1, 251, TRANSIENT, body, None),
        // A permanent, exhausted or uncertain failure is the typed 503.
        (
            1,
            2,
            &[],
            r#"{"text":"Different command"}"#,
            Some(unavailable),
        ),
        (
            TRANSACTION_ATTEMPTS,
            246,
            TRANSIENT,
            body,
            Some(unavailable),
        ),
        (1, 50, UNCERTAIN, body, Some(unavailable)),
    ];
    for (failures, code, labels, request, expected) in cases {
        let case = format!("{failures} x code {code} {labels:?}");
        barriers.failed.lock().unwrap().clear();
        fail_barriers(&admin, &app, failures, code, labels).await;
        let (status, problem): (StatusCode, Value) = Box::pin(send(&router, &agent, request)).await;
        clear_failpoint(&admin).await;
        match expected {
            Some((expected_status, expected_code)) => {
                assert_eq!(status, expected_status, "{case}: {problem}");
                assert_eq!(problem["code"], expected_code, "{case}");
            }
            None => assert_eq!((status, problem), accepted, "{case}"),
        }
        // Exactly the injected failures, all at the authorization barrier.
        assert_eq!(
            *barriers.failed.lock().unwrap(),
            vec![code; failures],
            "{case}"
        );
        assert_eq!(durable(&store, &client, &name).await, recorded, "{case}");
        assert_eq!(commands.reserves.load(Ordering::SeqCst), 1, "{case}");
    }
    admin.database(&name).drop().await.unwrap();
    client.shutdown().await;
    admin.shutdown().await;
}

/// The read of a request whose barrier the final-fence seam fails: initial
/// authorization is the first snapshot read and the final revalidation fence
/// (`AgentCommandService::fence`) the second. The test checks the count.
const FINAL_FENCE_READ: usize = 2;

/// The Input router's authorization store with one test seam: when armed, it
/// arms the barrier failpoint immediately before the request's final fence
/// read, after initial authorization has passed. Every read delegates.
struct FinalFenceAccess {
    inner: Arc<MongoSandboxStore>,
    admin: Client,
    app: String,
    barriers: Arc<Barriers>,
    reads: AtomicUsize,
    after_write: Option<Arc<Commands>>,
    arm: Mutex<Option<(usize, i32, &'static [&'static str])>>,
}

impl FinalFenceAccess {
    /// Count this request's reads from zero and arm `failures` at its fence.
    fn arm(&self, failure: Option<(usize, i32, &'static [&'static str])>) {
        self.reads.store(0, Ordering::SeqCst);
        *self.arm.lock().unwrap() = failure;
    }
}

#[async_trait::async_trait]
impl ResourceAccessStore for FinalFenceAccess {
    async fn personal_agent_page_fence(
        &self,
        agents: &[Agent],
    ) -> Result<Option<Vec<ResourceAccessSnapshot>>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::personal_agent_page_fence(&self.inner, agents)
            .await
    }
    async fn personal_agent_orphan_fence(
        &self,
        agents: &[Agent],
    ) -> Result<Option<PersonalAgentOrphanFence>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::personal_agent_orphan_fence(&self.inner, agents)
            .await
    }
    async fn organization_agent_page_fence(
        &self,
        agents: &[Agent],
    ) -> Result<Option<Vec<ResourceAccessSnapshot>>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::organization_agent_page_fence(
            &self.inner,
            agents,
        )
        .await
    }
    async fn personal_agent_inventory_fence(
        &self,
        agents: &[Agent],
        parents: &[ResourceTarget],
    ) -> Result<Option<PersonalAgentInventoryFence>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::personal_agent_inventory_fence(
            &self.inner,
            agents,
            parents,
        )
        .await
    }
    async fn agent_observation_snapshots(
        &self,
        agents: &[AgentId],
    ) -> Result<
        Vec<Result<ResourceAccessSnapshot, ResourceAccessStoreError>>,
        ResourceAccessStoreError,
    > {
        <MongoSandboxStore as ResourceAccessStore>::agent_observation_snapshots(&self.inner, agents)
            .await
    }
    async fn organization_sandboxes(
        &self,
        organization: &SubjectId,
        query: &layer2_core::sandbox::OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::organization_sandboxes(
            &self.inner,
            organization,
            query,
        )
        .await
    }
    async fn shared_sandboxes(
        &self,
        recipient: &SubjectId,
        organizations: &[SubjectId],
        query: &layer2_core::sandbox::OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::shared_sandboxes(
            &self.inner,
            recipient,
            organizations,
            query,
        )
        .await
    }
    async fn organization_agents(
        &self,
        organization: &SubjectId,
        query: &layer2_core::sandbox::AgentListQuery,
        page: &layer2_core::sandbox::store::PageRequest,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::organization_agents(
            &self.inner,
            organization,
            query,
            page,
        )
        .await
    }
    async fn resource_access_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        let read = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
        if self
            .after_write
            .as_ref()
            .map_or(read == FINAL_FENCE_READ, |store| {
                store.reserves.load(Ordering::SeqCst) != 0
            })
        {
            let failure = self.arm.lock().unwrap().take();
            if let Some((times, code, labels)) = failure {
                self.barriers.armed.store(true, Ordering::SeqCst);
                fail_barriers(&self.admin, &self.app, times, code, labels).await;
            }
        }
        <MongoSandboxStore as ResourceAccessStore>::resource_access_snapshot(&self.inner, target)
            .await
    }
    async fn resource_access_observation_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::resource_access_observation_snapshot(
            &self.inner,
            target,
        )
        .await
    }
    async fn agent_projection_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::agent_projection_snapshot(&self.inner, target)
            .await
    }
    async fn confirm_agent_projection_orphan(
        &self,
        agent: &Agent,
    ) -> Result<bool, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::confirm_agent_projection_orphan(
            &self.inner,
            agent,
        )
        .await
    }
    async fn resource_access_snapshots(
        &self,
        targets: &[ResourceTarget],
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceAccessStore>::resource_access_snapshots(&self.inner, targets)
            .await
    }
}

#[async_trait::async_trait]
impl ResourceShareStore for FinalFenceAccess {
    async fn share_mutation_receipt(
        &self,
        operation_id: &str,
    ) -> Result<Option<ShareMutationReceipt>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceShareStore>::share_mutation_receipt(&self.inner, operation_id)
            .await
    }
    async fn mutate_share(
        &self,
        request: ShareMutation,
    ) -> Result<ShareMutationReceipt, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceShareStore>::mutate_share(&self.inner, request).await
    }
    async fn resource_share(
        &self,
        id: &str,
    ) -> Result<Option<ResourceShare>, ResourceAccessStoreError> {
        <MongoSandboxStore as ResourceShareStore>::resource_share(&self.inner, id).await
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
fn input_final_revalidation_fence_barrier_failures_keep_typed_outcomes() {
    on_input_test_thread(
        "input-final-fence-barrier",
        final_revalidation_fence_barrier,
    );
}

async fn final_revalidation_fence_barrier() {
    let InputFixture {
        admin,
        name,
        app,
        barriers,
        client,
        store,
        agent,
        commands,
    } = Box::pin(input_fixture("rest_final_fence_barrier")).await;
    let access = Arc::new(FinalFenceAccess {
        inner: store.clone(),
        admin: admin.clone(),
        app: app.clone(),
        barriers: barriers.clone(),
        reads: AtomicUsize::new(0),
        after_write: None,
        arm: Mutex::new(None),
    });
    let router = Box::pin(router_with_access(
        &client,
        &name,
        commands.clone(),
        access.clone(),
    ))
    .await;
    let body = r#"{"text":"Inspect this."}"#;
    let accepted = Box::pin(send(&router, &agent, body)).await;
    assert_eq!(accepted, (StatusCode::ACCEPTED, json!({"queued":true})));
    let recorded = durable(&store, &client, &name).await;
    assert!(recorded.iter().all(|rows| rows.len() == 1), "{recorded:?}");
    // An unfailed replay reads authority exactly twice: initial authorization,
    // then the final revalidation fence, which the seam therefore targets.
    access.arm(None);
    assert_eq!(Box::pin(send(&router, &agent, body)).await, accepted);
    assert_eq!(access.reads.load(Ordering::SeqCst), FINAL_FENCE_READ);

    let changed = r#"{"text":"Different command"}"#;
    let replay_refused = (StatusCode::UNPROCESSABLE_ENTITY, "idempotency_key_reused");
    let unavailable = (
        StatusCode::SERVICE_UNAVAILABLE,
        "resource_access_unavailable",
    );
    let cases: [Case<'static>; 5] = [
        // The final fence recovers, then idempotency refuses the changed body.
        (1, 246, TRANSIENT, changed, Some(replay_refused)),
        // The final fence recovers within the budget, then the receipt replays.
        (TRANSACTION_ATTEMPTS - 1, 112, TRANSIENT, body, None),
        // An exhausted, permanent or uncertain final fence is the typed 503.
        (
            TRANSACTION_ATTEMPTS,
            246,
            TRANSIENT,
            changed,
            Some(unavailable),
        ),
        (1, 2, &[], body, Some(unavailable)),
        (1, 50, UNCERTAIN, body, Some(unavailable)),
    ];
    for (failures, code, labels, request, expected) in cases {
        let case = format!("final fence: {failures} x code {code} {labels:?}");
        barriers.failed.lock().unwrap().clear();
        barriers.failed_armed.lock().unwrap().clear();
        barriers.armed.store(false, Ordering::SeqCst);
        barriers.before_arm.store(0, Ordering::SeqCst);
        access.arm(Some((failures, code, labels)));
        let (status, problem): (StatusCode, Value) = Box::pin(send(&router, &agent, request)).await;
        clear_failpoint(&admin).await;
        assert!(
            access.arm.lock().unwrap().is_none(),
            "{case}: the final fence read ran"
        );
        match expected {
            Some((expected_status, expected_code)) => {
                assert_eq!(status, expected_status, "{case}: {problem}");
                assert_eq!(problem["code"], expected_code, "{case}");
            }
            None => assert_eq!((status, problem), accepted, "{case}"),
        }
        // Initial authorization opened its one barrier and passed before the
        // failpoint was armed; exactly the injected failures then hit barriers
        // opened after it, at the final revalidation fence.
        assert_eq!(barriers.before_arm.load(Ordering::SeqCst), 1, "{case}");
        assert_eq!(
            access.reads.load(Ordering::SeqCst),
            FINAL_FENCE_READ,
            "{case}"
        );
        assert_eq!(
            *barriers.failed.lock().unwrap(),
            vec![code; failures],
            "{case}"
        );
        assert!(
            barriers
                .failed_armed
                .lock()
                .unwrap()
                .iter()
                .all(|armed| *armed),
            "{case}: a failure hit a barrier opened before the final fence"
        );
        assert_eq!(durable(&store, &client, &name).await, recorded, "{case}");
        assert_eq!(commands.reserves.load(Ordering::SeqCst), 1, "{case}");
    }
    admin.database(&name).drop().await.unwrap();
    client.shutdown().await;
    admin.shutdown().await;
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
fn keyless_response_acknowledges_its_committed_message_during_an_authority_read_outage() {
    on_input_test_thread("keyless-response-receipt", keyless_receipt);
}

async fn keyless_receipt() {
    use super::rest_receipt_recovery_tests::{owner_post, Authority};
    use layer1_public::responses::v2::{router, ResponsesV2State};
    use layer2_core::sandbox::AgentReadService;
    use tower::ServiceExt;

    let f = input_fixture("keyless_response").await;
    let access = Arc::new(layer2_core::resource_access::ResourceAccessService::new(
        Arc::new(FinalFenceAccess {
            inner: f.store.clone(),
            admin: f.admin.clone(),
            app: f.app.clone(),
            barriers: f.barriers.clone(),
            reads: AtomicUsize::new(0),
            after_write: Some(f.commands.clone()),
            arm: Mutex::new(Some((20, 13, &[]))),
        }),
        Arc::new(Authority),
    ));
    let app = router(ResponsesV2State::new(
        layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
        AgentCommandService::new(f.commands.clone(), access.clone(), Arc::new(Authority)),
        AgentReadService::new(
            f.store.clone(),
            Arc::new(crate::projections::UnavailableSandboxResources),
        )
        .with_resource_access(access),
    ));
    let mut req = owner_post(
        &f.agent,
        format!("/api/v2/agents/{}/responses", f.agent.id),
        r#"{"input":"private fixture input","stream":true}"#,
    );
    req.headers_mut().remove("idempotency-key");
    let response = app.oneshot(req).await.unwrap();
    clear_failpoint(&f.admin).await;
    let row = f
        .store
        .agent_commands
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(f.commands.reserves.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.store
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    assert_eq!(*f.barriers.failed.lock().unwrap(), [13]);
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["x-cma-command-id"],
        row.get_str("_id").unwrap()
    );
    assert_eq!(
        response.headers()["x-cma-response-id"],
        row.get_str("response_id").unwrap()
    );
    let bytes = axum::body::to_bytes(response.into_body(), 2048)
        .await
        .unwrap();
    let body = std::str::from_utf8(&bytes).unwrap();
    assert!(body.contains("response_observation_unavailable"));
    assert!(!body.contains("private fixture input"));
    assert!(!body.lines().any(|line| line.starts_with("id:")));
    f.admin.database(&f.name).drop().await.unwrap();
}
