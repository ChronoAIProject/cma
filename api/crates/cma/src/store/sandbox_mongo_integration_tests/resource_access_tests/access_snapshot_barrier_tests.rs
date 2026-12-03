//! Every authorization read retries a transient failure of its transaction's
//! opening snapshot barrier within its attempt budget, as it retries a
//! transient read; any other start failure stays final (503
//! `resource_access_unavailable` at the public interface).
use super::*;
use crate::store::sandbox_mongo::TRANSACTION_ATTEMPTS;
use layer2_core::sandbox::provider_associations::AgentProviderAssociationStore as _;
use layer2_core::sandbox::store::{AgentProvenanceInventoryStore as _, AgentProvenanceStore as _};
use layer2_core::sandbox::HierarchyReadStore as _;

const TRANSIENT: &[&str] = &["TransientTransactionError"];
const NO_LABELS: &[&str] = &[];

type Command = (String, Document);

#[derive(Default)]
struct Started(Mutex<Vec<Command>>);

impl Started {
    fn take(&self) -> Vec<Command> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// A reader bound to the application database exactly as production binds it
/// (`store/mongo/options.rs`), so every authorization transaction opens with
/// the collectionless barrier `aggregate: 1` (`transaction_barrier.rs`).
async fn production_reader(name: &str, app: &str, started: &Arc<Started>) -> Client {
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    crate::store::transaction_barrier::bind(&mut options, name);
    options.app_name = Some(app.to_owned());
    let started = started.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            started
                .0
                .lock()
                .unwrap()
                .push((event.command_name, event.command));
        }
    }));
    Client::with_options(options).unwrap()
}

fn is_barrier(command: &Document) -> bool {
    matches!(command.get("aggregate"), Some(Bson::Int32(1)))
}

fn barriers(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|(_, command)| is_barrier(command))
        .count()
}

fn lineage_reads(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|(_, command)| command.get_str("aggregate").is_ok())
        .count()
}

/// The server session and transaction number a command ran under.
fn transaction(command: &Document) -> Option<(Document, i64)> {
    let session = command.get_document("lsid").ok()?.clone();
    Some((session, command.get_i64("txnNumber").ok()?))
}

/// Every attempt is its own transaction opened by the barrier; the read runs
/// only in the transaction of the attempt that started, which ends with an
/// abort; nothing writes or commits.
fn assert_read_only_attempts(commands: &[Command], attempts: usize, recovers: bool, case: &str) {
    let opened: Vec<_> = commands
        .iter()
        .filter(|(_, command)| is_barrier(command))
        .map(|(_, command)| {
            assert!(
                matches!(command.get_bool("startTransaction"), Ok(true)),
                "{case}"
            );
            transaction(command).expect("the barrier runs in a transaction")
        })
        .collect();
    assert_eq!(opened.len(), attempts, "{case}: one barrier per attempt");
    let fresh: std::collections::HashSet<_> = opened
        .iter()
        .map(|(session, txn)| (format!("{session:?}"), *txn))
        .collect();
    assert_eq!(
        fresh.len(),
        attempts,
        "{case}: each attempt is a new transaction"
    );
    for (name, _) in commands {
        assert!(
            !matches!(
                name.as_str(),
                "insert"
                    | "update"
                    | "delete"
                    | "findAndModify"
                    | "bulkWrite"
                    | "commitTransaction"
            ),
            "{case}: an authorization read sent {name}"
        );
    }
    let read: Vec<_> = commands
        .iter()
        .filter(|(name, command)| {
            !is_barrier(command) && !matches!(name.as_str(), "abortTransaction" | "killCursors")
        })
        .collect();
    let Some(started) = opened.last().filter(|_| recovers) else {
        assert!(
            read.is_empty(),
            "{case}: no read after a failed start: {read:?}"
        );
        return;
    };
    assert!(!read.is_empty(), "{case}: the started attempt reads");
    for (name, command) in read {
        assert_eq!(
            transaction(command).as_ref(),
            Some(started),
            "{case}: {name} ran outside the started attempt's transaction"
        );
    }
    assert!(
        commands
            .iter()
            .any(|(name, command)| name == "abortTransaction"
                && transaction(command).as_ref() == Some(started)),
        "{case}: the read-only transaction ends with an abort"
    );
}

/// Fail this reader's next `times` aggregates with `code` and `labels`.
async fn fail_aggregates(admin: &Client, app: &str, times: usize, code: i32, labels: &[&str]) {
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn transient_snapshot_barrier_failures_retry_within_the_read_budget() {
    let (admin, name) = database("access_snapshot_barrier").await;
    let app = format!("access-barrier-{}", uuid::Uuid::new_v4());
    let started = Arc::new(Started::default());
    let client = production_reader(&name, &app, &started).await;
    let (store, target) = fixture(&client, &name).await;
    let expected = store.resource_access_snapshot(&target).await.unwrap();
    let opening = unfailed_transactional_read(&store, &target, &started).await;
    assert_eq!(
        (barriers(&opening), lineage_reads(&opening)),
        (1, 1),
        "the production-bound reader opens each transaction with the barrier"
    );
    // (failures, code, labels, recovers): WriteConflict, SnapshotUnavailable and
    // NoSuchTransaction with the transient label; the whole budget; a
    // non-transient error; and an uncertain earlier transaction.
    let cases: [(usize, i32, &[&str], bool); 7] = [
        (1, 112, TRANSIENT, true),
        (1, 246, TRANSIENT, true),
        (1, 251, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS - 1, 246, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS, 246, TRANSIENT, false),
        (1, 2, NO_LABELS, false),
        (
            1,
            50,
            &[
                "TransientTransactionError",
                "UnknownTransactionCommitResult",
            ],
            false,
        ),
    ];
    for (failures, code, labels, recovers) in cases {
        let case = format!("{failures} x code {code} {labels:?}");
        for snapshot_session in [false, true] {
            let reader = store.clone().with_access_snapshot_session(snapshot_session);
            started.take();
            fail_aggregates(&admin, &app, failures, code, labels).await;
            let result = reader.resource_access_snapshot(&target).await;
            clear_failpoint(&admin).await;
            let commands = started.take();
            // A transient failure is retried on a fresh session up to the budget;
            // any other failure is final after one attempt.
            let attempts = if labels == TRANSIENT {
                failures + usize::from(recovers)
            } else {
                1
            };
            if snapshot_session {
                // No transaction, so no barrier: the read's own policy applies.
                assert_eq!(barriers(&commands), 0, "{case}");
                assert_eq!(lineage_reads(&commands), attempts, "{case}");
            } else {
                assert_eq!(barriers(&commands), attempts, "{case}");
                assert_eq!(lineage_reads(&commands), usize::from(recovers), "{case}");
            }
            if recovers {
                assert_eq!(
                    result.as_ref(),
                    Ok(&expected),
                    "{case}, session {snapshot_session}"
                );
            } else {
                assert_eq!(
                    result,
                    Err(ResourceAccessStoreError::Unavailable),
                    "{case}, session {snapshot_session}"
                );
            }
            // Nothing is left behind: the next read is the same coherent snapshot.
            assert_eq!(
                reader.resource_access_snapshot(&target).await.as_ref(),
                Ok(&expected)
            );
        }
    }
    admin.database(&name).drop().await.unwrap();
    client.shutdown().await;
    admin.shutdown().await;
}

/// The commands one unfailed transactional read sends.
async fn unfailed_transactional_read(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    started: &Started,
) -> Vec<Command> {
    started.take();
    store
        .clone()
        .with_access_snapshot_session(false)
        .resource_access_snapshot(target)
        .await
        .unwrap();
    started.take()
}

/// One authorization reader's contract at its transaction-opening barrier: it
/// opens with the barrier, a transient barrier failure recovers on a fresh
/// session with the same result, the attempt budget bounds repeated transient
/// failures, and a non-transient failure is final after one attempt.
async fn barrier_contract<F, Fut>(name: &str, admin: &Client, app: &str, started: &Started, read: F)
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = String>,
{
    started.take();
    let baseline = read().await;
    assert_read_only_attempts(&started.take(), 1, true, name);
    assert!(!baseline.contains("Unavailable"), "{name}: {baseline}");
    for (failures, code, labels, recovers) in [
        (1, 246, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS - 1, 112, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS, 246, TRANSIENT, false),
        (1, 2, NO_LABELS, false),
    ] {
        fail_aggregates(admin, app, failures, code, labels).await;
        let outcome = read().await;
        clear_failpoint(admin).await;
        let attempts = if labels == TRANSIENT {
            failures + usize::from(recovers)
        } else {
            1
        };
        let case = format!("{name}: {failures} x code {code} {labels:?}");
        assert_read_only_attempts(&started.take(), attempts, recovers, &case);
        if recovers {
            assert_eq!(outcome, baseline, "{case}");
        } else {
            assert!(outcome.contains("Unavailable"), "{case}: {outcome}");
        }
    }
    assert_eq!(read().await, baseline, "{name} reads normally afterwards");
}

/// One production-bound store and the identities every reader is asked about.
/// The fixture Sandbox is shared whole with `org`, so the organization and
/// shared readers return a populated, authorized page.
struct Readers {
    admin: Client,
    name: String,
    app: String,
    started: Arc<Started>,
    client: Client,
    store: MongoSandboxStore,
    target: ResourceTarget,
    lineage: ResourceLineage,
    organizations: [SubjectId; 1],
    recipient: SubjectId,
    page: PageRequest,
    sandboxes: layer2_core::sandbox::OwnerSandboxQuery,
    agents: layer2_core::sandbox::AgentListQuery,
}

impl Readers {
    async fn open() -> Self {
        let (admin, name) = database("access_reader_barriers").await;
        let app = format!("access-readers-{}", uuid::Uuid::new_v4());
        let started = Arc::new(Started::default());
        let client = production_reader(&name, &app, &started).await;
        let (store, target) = fixture(&client, &name).await;
        let sandbox_id = store
            .resource_access_snapshot(&target)
            .await
            .unwrap()
            .lineage
            .sandbox
            .id;
        let whole = store
            .resource_access_snapshot(&ResourceTarget::Sandbox { sandbox_id })
            .await
            .unwrap();
        store
            .mutate_share(mutation(&whole, "barrier-whole", ShareMode::View))
            .await
            .unwrap();
        let lineage = store
            .resource_access_snapshot(&target)
            .await
            .unwrap()
            .lineage;
        let page = PageRequest::new(10, None).unwrap();
        Self {
            organizations: [SubjectId::new("org")],
            recipient: SubjectId::new("recipient"),
            sandboxes: layer2_core::sandbox::OwnerSandboxQuery {
                page: page.clone(),
                ..Default::default()
            },
            agents: Default::default(),
            page,
            admin,
            name,
            app,
            started,
            client,
            store,
            target,
            lineage,
        }
    }

    fn subject(&self) -> &SubjectId {
        &self.lineage.sandbox.owner
    }

    fn person(&self) -> ResourceOwner {
        ResourceOwner::Person {
            subject: self.subject().clone(),
        }
    }

    fn organization(&self) -> ResourceOwner {
        ResourceOwner::Organization {
            subject: self.organizations[0].clone(),
        }
    }

    fn sandbox(&self) -> &SandboxId {
        &self.lineage.sandbox.id
    }

    fn workspace(&self) -> &WorkspaceId {
        &self.lineage.workspace.as_ref().unwrap().id
    }

    fn agent(&self) -> &AgentId {
        &self.lineage.agent.as_ref().unwrap().id
    }

    /// An Agent, its Workspace and its Sandbox in one batch.
    fn mixed_targets(&self) -> [ResourceTarget; 3] {
        [
            self.target.clone(),
            ResourceTarget::Workspace {
                workspace_id: self.workspace().clone(),
            },
            ResourceTarget::Sandbox {
                sandbox_id: self.sandbox().clone(),
            },
        ]
    }

    async fn close(self) {
        self.admin.database(&self.name).drop().await.unwrap();
        self.client.shutdown().await;
        self.admin.shutdown().await;
    }
}

fn sandbox_ids(rows: &[ResourceAccessSnapshot]) -> Vec<&SandboxId> {
    rows.iter().map(|row| &row.lineage.sandbox.id).collect()
}

fn agent_ids(rows: &[ResourceAccessSnapshot]) -> Vec<&AgentId> {
    rows.iter()
        .map(|row| &row.lineage.agent.as_ref().unwrap().id)
        .collect()
}

fn usage_agent_ids(
    rows: &[layer2_core::sandbox::store::AgentChannelUsageSnapshot],
) -> Vec<&AgentId> {
    rows.iter()
        .map(|row| &row.provenance.resource.lineage.agent.as_ref().unwrap().id)
        .collect()
}

/// One test per authorization reader, each through its public store method
/// with its own terminal mapping. The unfailed result must match the typed
/// expectation; every barrier case must then reproduce it exactly.
macro_rules! reader_barrier_tests {
    ($($test:ident: $reader:literal => |$r:ident| $read:expr, expect |$v:ident| $expect:expr;)*) => {$(
        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
        async fn $test() {
            let readers = Readers::open().await;
            let $r = &readers;
            let clean = $read.await;
            let $v = &clean;
            assert!($expect, "{}: {:?}", $reader, clean);
            barrier_contract($reader, &$r.admin, &$r.app, &$r.started, || async move {
                format!("{:?}", $read.await)
            })
            .await;
            readers.close().await;
        }
    )*};
}

reader_barrier_tests! {
    resource_authority_retries_a_transient_barrier: "resource authority" =>
        |r| r.store.resource_access_snapshot(&r.target),
        expect |v| v.as_ref().is_ok_and(|s| agent_ids(std::slice::from_ref(s)) == [r.agent()]);
    organization_sandboxes_retry_a_transient_barrier: "organization Sandboxes" =>
        |r| r.store.organization_sandboxes(&r.organizations[0], &r.sandboxes),
        expect |v| v.as_ref().is_ok_and(|rows| sandbox_ids(rows) == [r.sandbox()]);
    shared_sandboxes_retry_a_transient_barrier: "shared Sandboxes" =>
        |r| r.store.shared_sandboxes(&r.recipient, &r.organizations, &r.sandboxes),
        expect |v| v.as_ref().is_ok_and(|rows| sandbox_ids(rows) == [r.sandbox()]);
    organization_agents_retry_a_transient_barrier: "organization Agents" =>
        |r| r.store.organization_agents(&r.organizations[0], &r.agents, &r.page),
        expect |v| v.as_ref().is_ok_and(|rows| agent_ids(rows) == [r.agent()]);
    multi_target_authority_retries_a_transient_barrier: "multi-target authority" =>
        |r| r.store.resource_access_snapshots(&r.mixed_targets()),
        // One transaction: every row reads the same Sandbox revision.
        expect |v| v.as_ref().is_ok_and(|rows| rows.len() == 3
            && rows.iter().all(|row| row.lineage.sandbox == rows[0].lineage.sandbox)
            && rows[0].lineage.agent.as_ref().map(|a| &a.id) == Some(r.agent())
            && rows[2].lineage.agent.is_none());
    sandbox_hierarchy_retries_a_transient_barrier: "Sandbox hierarchy" =>
        |r| r.store.read_sandbox_hierarchy(r.sandbox()),
        expect |v| matches!(v, Ok(Some(record)) if &record.sandbox.id == r.sandbox()
            && record.agents.iter().map(|agent| &agent.id).eq([r.agent()]));
    workspace_hierarchy_retries_a_transient_barrier: "Workspace hierarchy" =>
        |r| r.store.read_workspace_hierarchy(r.workspace()),
        expect |v| matches!(v, Ok(Some(record)) if &record.workspace.id == r.workspace());
    agent_provenance_retries_a_transient_barrier: "Agent provenance" =>
        |r| r.store.agent_provenance_snapshot(r.agent()),
        expect |v| v.as_ref().is_ok_and(|s| agent_ids(std::slice::from_ref(&s.resource)) == [r.agent()]);
    missing_agent_provenance_retries_a_transient_barrier: "missing Agent provenance" =>
        |r| r.store.agent_provenance_snapshot(&AgentId("agt_missing".into())),
        expect |v| matches!(v, Err(SandboxStoreError::NotFound));
    agent_provenance_inventory_retries_a_transient_barrier: "Agent provenance inventory" =>
        |r| r.store.scan_agent_provenance_inventory(&r.person(), &r.agents, &r.page),
        expect |v| v.as_ref().is_ok_and(|rows| usage_agent_ids(rows) == [r.agent()]);
    organization_agent_provenance_inventory_retries_a_transient_barrier:
        "organization Agent provenance inventory" =>
        |r| r.store.scan_agent_provenance_inventory(&r.organization(), &r.agents, &r.page),
        expect |v| v.as_ref().is_ok_and(|rows| usage_agent_ids(rows) == [r.agent()]);
    personal_agent_provenance_inventory_retries_a_transient_barrier:
        "personal Agent provenance inventory" =>
        |r| async {
            // The scan's omissions carry no debug form; the fixture has none.
            r.store
                .scan_personal_agent_provenance_inventory(r.subject(), &r.agents, &r.page)
                .await
                .map(|scan| (scan.complete, scan.omitted.len()))
        },
        expect |v| v.as_ref().is_ok_and(|(rows, omitted)| usage_agent_ids(rows) == [r.agent()]
            && *omitted == 0);
    shared_agent_provenance_inventory_retries_a_transient_barrier:
        "shared Agent provenance inventory" =>
        |r| r.store.scan_shared_agent_provenance_inventory(
            &r.recipient, &r.organizations, &r.agents, &r.page),
        expect |v| v.as_ref().is_ok_and(|rows| usage_agent_ids(rows) == [r.agent()]);
    agent_provider_associations_retry_a_transient_barrier: "Agent provider associations" =>
        |r| r.store.agent_provider_associations(r.subject(), r.agent(), &r.page),
        // The fixture binds no provider conversation: an authorized, empty page.
        expect |v| v.as_ref().is_ok_and(|s| s.records.is_empty()
            && agent_ids(std::slice::from_ref(&s.provenance.resource)) == [r.agent()]);
}
