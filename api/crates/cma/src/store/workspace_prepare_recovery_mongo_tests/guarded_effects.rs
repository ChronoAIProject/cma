use super::*;
use crate::store::sandbox_mongo::start_transaction;
use crate::store::work_publication::workspace::fence_expired_effect_outcome;
use crate::store::workspace_admission::commit::{
    effect_runtime_target, pin_effect_target_outcome, renew_workspace_operation, NumberedRenewal,
};
use cma_am_mongo_primitives::guarded::TransitionOutcome::{Applied, StaleFence, Superseded};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceWorkerStore, WorktreeStore,
};
use layer2_core::sandbox::{SandboxCredentialAuthority, Worktree, WorktreeStatus};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Collection,
};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

struct Fixture {
    client: Client,
    name: String,
    store: MongoSandboxStore,
    parent: Sandbox,
    claimed: Workspace,
    lease: ActiveOpLease,
    worktree: Option<Worktree>,
    selectors: Arc<Mutex<Vec<Document>>>,
}

impl Fixture {
    async fn new(removing: bool) -> Self {
        let (client, name, _) = database("numbered_workspace_guard").await;
        let (store, selectors) = observe_workspace_writes(&name).await;
        Self::seed(client, name, store, selectors, removing, removing).await
    }

    async fn seed(
        client: Client,
        name: String,
        store: MongoSandboxStore,
        selectors: Arc<Mutex<Vec<Document>>>,
        removing: bool,
        extend_lease: bool,
    ) -> Self {
        let mut parent = sandbox(
            "sbx_guarded",
            "owner",
            "guarded",
            SandboxStatus::Active,
            "fixture",
        );
        retain_test_home(&mut parent);
        parent.runtime.as_mut().unwrap().boot_id = Some("a".repeat(32));
        parent.credential.key_generation = 1;
        parent.credential.delivered = true;
        parent.credential.current = Some(SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "fixture-id".into(),
            provider_state_version: 1,
            issued_at: NOW.into(),
            expires_at: "2027-01-01T00:00:00Z".into(),
            grant_fingerprint: "a".repeat(64),
        });
        store.create_sandbox(parent.clone()).await.unwrap();
        let shard = i32::from(layer2_core::sandbox_shard_id(parent.id.as_str()));
        update(
            &store.sandboxes,
            parent.id.as_str(),
            doc! {"$set": {"shard_id": shard}},
        )
        .await;
        let mut target = workspace(&parent);
        let now = layer2_core::now_rfc3339();
        let worktree = if removing {
            store.create_workspace(target.clone()).await.unwrap();
            let worktree = Worktree {
                id: WorktreeId("wkt_guarded".into()),
                workspace_id: target.id.clone(),
                sandbox_id: parent.id.clone(),
                owner: parent.owner.clone(),
                name: "wt-1".into(),
                path: format!("{}/.worktrees/wt-1", target.path),
                branch: "cma/wt-1".into(),
                base_commit: "a".repeat(40),
                status: WorktreeStatus::Removed,
                agent_id: None,
                revision: 1,
            };
            store.create_worktree(worktree.clone()).await.unwrap();
            store
                .begin_workspace_removal(&target.id, &target.owner, now.clone())
                .await
                .unwrap();
            Some(worktree)
        } else {
            target.status = WorkspaceStatus::Preparing;
            target.ready_at = None;
            target.resolved_commit = None;
            target.work.reset_schedule(now.clone());
            store
                .admit_workspace(WorkspaceAdmission {
                    workspace: target.clone(),
                    kind: WorkspaceAdmissionKind::Manual,
                    binding: None,
                    event_at: now.clone(),
                })
                .await
                .unwrap();
            None
        };
        let claimed = store
            .claim_workspace_work(&target.id, "fixture-member", now, future(3))
            .await
            .unwrap()
            .unwrap();
        let mut lease = claimed.operation_lease().unwrap().clone();
        assert_eq!(store.workspace_operation(&claimed).await.unwrap().0, lease);
        if extend_lease {
            let until = future(60);
            lease.lease_until_ms = DateTime::parse_rfc3339_str(&until)
                .unwrap()
                .timestamp_millis();
            update(
                &store.workspaces,
                claimed.id.as_str(),
                doc! {"$set": {
                    "op_lease.lease_until_ms": lease.lease_until_ms,
                    "work_lease_expires_at": &until,
                    "record.work.lease.expires_at": &until,
                }},
            )
            .await;
        }
        let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        Self {
            client,
            name,
            store,
            parent,
            claimed,
            lease,
            worktree,
            selectors,
        }
    }

    async fn advance_operation(&self) -> (Workspace, ActiveOpLease) {
        let mut successor = self.lease.clone();
        successor.op_fence += 1;
        let fence = i64::try_from(successor.op_fence).unwrap();
        update(
            &self.store.workspaces,
            self.claimed.id.as_str(),
            doc! {"$set": {
                "op_lease.op_fence": fence,
                "workspace_operation_claim.op_fence": fence,
            }},
        )
        .await;
        assert_eq!(
            self.store.workspace_operation(&self.claimed).await,
            Err(SandboxStoreError::Conflict)
        );
        let mut current = self.claimed.clone();
        current.hydrate_operation_lease(Some(successor.clone()));
        assert_eq!(
            self.store.workspace_operation(&current).await.unwrap().0,
            successor
        );
        (current, successor)
    }

    async fn snapshot(
        &self,
    ) -> (
        Document,
        Document,
        Option<Document>,
        Vec<layer2_core::sandbox::SandboxEvent>,
    ) {
        let worktree = match &self.worktree {
            Some(tree) => Some(read(&self.store.worktrees, tree.id.as_str()).await),
            None => None,
        };
        (
            read(&self.store.workspaces, self.claimed.id.as_str()).await,
            read(&self.store.sandboxes, self.parent.id.as_str()).await,
            worktree,
            self.store
                .sandbox_events(&self.parent.id, 0, 20)
                .await
                .unwrap(),
        )
    }

    fn start_observing(&self) {
        self.selectors.lock().unwrap().clear();
    }

    fn assert_selector(&self, expected: &ActiveOpLease, extra: &str) {
        assert_workspace_write_selector(
            &self.selectors.lock().unwrap(),
            &self.claimed,
            expected,
            extra,
        );
    }

    async fn drop_database(self) {
        self.client.database(&self.name).drop().await.unwrap();
    }
}

pub(super) async fn observe_workspace_writes(
    name: &str,
) -> (MongoSandboxStore, Arc<Mutex<Vec<Document>>>) {
    let selectors = Arc::new(Mutex::new(Vec::new()));
    let observed = selectors.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        let command = event.command;
        let selector = if command.get_str("update").ok() == Some("workspaces") {
            command
                .get_array("updates")
                .ok()
                .and_then(|updates| updates.first())
                .and_then(Bson::as_document)
                .and_then(|update| update.get_document("q").ok())
        } else if command.get_str("findAndModify").ok() == Some("workspaces") {
            command.get_document("query").ok()
        } else {
            None
        };
        if let Some(selector) = selector {
            observed.lock().unwrap().push(selector.clone());
        }
    }));
    let traced = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&traced, name).await.unwrap();
    (store, selectors)
}

pub(super) fn assert_workspace_write_selector(
    captured: &[Document],
    claimed: &Workspace,
    expected: &ActiveOpLease,
    extra: &str,
) {
    assert_eq!(captured.len(), 1, "{captured:?}");
    let selector = &captured[0];
    assert_eq!(selector.get_str("_id").unwrap(), claimed.id.as_str());
    assert_eq!(
        selector.get_i64("op_lease.op_fence").unwrap(),
        i64::try_from(expected.op_fence).unwrap()
    );
    assert_eq!(
        selector.get_document("$expr").unwrap(),
        &doc! {"$and": [
            {"$eq": [{"$type": "$status"}, "string"]},
            {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
        ]}
    );
    let predicates = selector.get_array("$and").unwrap();
    assert!(predicates.contains(&Bson::Document(doc! {"status": claimed.status.name()})));
    assert!(predicates
        .iter()
        .any(|predicate| predicate.to_string().contains(extra)));
}

async fn read(rows: &Collection<Document>, id: &str) -> Document {
    rows.find_one(doc! {"_id": id}).await.unwrap().unwrap()
}

async fn update(rows: &Collection<Document>, id: &str, mutation: Document) {
    let result = rows.update_one(doc! {"_id": id}, mutation).await.unwrap();
    assert_eq!(result.matched_count, 1);
}

fn future(seconds: u64) -> String {
    layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(seconds))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_expiry_classifies_stale_and_current_fences() {
    let f = Fixture::new(true).await;
    let (current, mut successor) = f.advance_operation().await;
    let before = f.snapshot().await;
    f.start_observing();
    assert_eq!(
        fence_expired_effect_outcome(&f.store, &current, &successor)
            .await
            .unwrap(),
        Superseded
    );
    f.assert_selector(&successor, "op_lease.deadline_at_ms");
    assert_eq!(f.snapshot().await, before);

    successor.deadline_at_ms = 1;
    let mut stale = f.lease.clone();
    stale.deadline_at_ms = 1;
    update(
        &f.store.workspaces,
        f.claimed.id.as_str(),
        doc! {"$set": {
            "op_lease.deadline_at_ms": 1_i64,
            "workspace_operation_claim.deadline_at_ms": 1_i64,
        }},
    )
    .await;
    let before = f.snapshot().await;
    f.start_observing();
    assert_eq!(
        fence_expired_effect_outcome(&f.store, &f.claimed, &stale)
            .await
            .unwrap(),
        StaleFence
    );
    f.assert_selector(&stale, "op_lease.deadline_at_ms");
    assert_eq!(
        f.store
            .fence_expired_workspace_effect(&f.claimed, &stale)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(f.snapshot().await, before);

    f.store
        .fence_expired_workspace_effect(&current, &successor)
        .await
        .unwrap();
    let after = f.snapshot().await;
    let mut expected = before;
    for field in ["op_lease", "workspace_operation_claim"] {
        expected
            .0
            .get_document_mut(field)
            .unwrap()
            .insert("phase", "fencing_rollback");
    }
    assert_eq!(after, expected);
    successor.phase = layer2_core::sandbox::lifecycle::OpExecPhase::FencingRollback;
    assert_eq!(
        f.store.workspace_operation(&current).await.unwrap(),
        (successor.clone(), successor.originating_fence())
    );
    f.drop_database().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_renewal_refuses_a_newer_numbered_fence_under_same_ordinary_claim() {
    let f = Fixture::new(false).await;
    let (current, successor) = f.advance_operation().await;
    let now = layer2_core::now_rfc3339();
    let requested = future(30);
    let before = f.snapshot().await;
    for (claim, lease, until, outcome) in [
        (&f.claimed, &f.lease, requested.as_str(), StaleFence),
        (&current, &successor, now.as_str(), Superseded),
    ] {
        let mut session = f.store.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let identity = crate::store::work_claim_authority::workspace_claim(claim).unwrap();
        assert!(matches!(
            renew_workspace_operation(&f.store, claim, lease, identity, until, &mut session).await.unwrap(),
            NumberedRenewal::Refused(actual) if actual == outcome
        ));
        session.commit_transaction().await.unwrap();
        f.start_observing();
        assert!(f
            .store
            .renew_workspace_authority(claim, &now, until)
            .await
            .unwrap()
            .is_none());
        f.assert_selector(lease, "workspace_operation_claim.originating_fence");
        assert_eq!(f.snapshot().await, before);
    }
    let grant = f
        .store
        .renew_workspace_authority(&current, &now, &requested)
        .await
        .unwrap()
        .unwrap();
    let after = f.snapshot().await.0;
    let persisted = after.get_document("op_lease").unwrap();
    let renewed_until = persisted.get_i64("lease_until_ms").unwrap();
    assert!(renewed_until > successor.lease_until_ms);
    assert_eq!(
        f.store
            .workspace_operation(&current)
            .await
            .unwrap()
            .0
            .lease_until_ms,
        renewed_until
    );
    assert_eq!(
        after.get_str("work_lease_expires_at").unwrap(),
        grant.expires_at
    );
    assert_eq!(
        after
            .get_document("record")
            .unwrap()
            .get_document("work")
            .unwrap()
            .get_document("lease")
            .unwrap()
            .get_str("expires_at")
            .unwrap(),
        grant.expires_at
    );
    assert!(
        DateTime::parse_rfc3339_str(&grant.expires_at).unwrap()
            > DateTime::parse_rfc3339_str(before.0.get_str("work_lease_expires_at").unwrap())
                .unwrap()
    );
    assert_eq!(
        after.get_document("workspace_operation_claim").unwrap(),
        before.0.get_document("workspace_operation_claim").unwrap()
    );
    f.drop_database().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_target_pin_classifies_stale_fence_and_preserves_companions() {
    let f = Fixture::new(true).await;
    let (current, successor) = f.advance_operation().await;
    let before = f.snapshot().await;
    assert!(!before.0.contains_key("workspace_effect_target"));
    f.start_observing();
    assert_eq!(
        pin_effect_target_outcome(&f.store, &f.claimed, &f.lease, &f.parent, &[])
            .await
            .unwrap(),
        StaleFence
    );
    f.assert_selector(&f.lease, "workspace_removal_victims");
    assert_eq!(
        f.store
            .pin_workspace_effect_target(&f.claimed, &f.lease, &f.parent, &[])
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(f.snapshot().await, before);

    let mut incompatible = effect_runtime_target(&successor, &f.parent).unwrap();
    incompatible.insert("boot", "b".repeat(32));
    update(
        &f.store.workspaces,
        current.id.as_str(),
        doc! {"$set": {"workspace_effect_target": incompatible}},
    )
    .await;
    let before = f.snapshot().await;
    f.start_observing();
    assert_eq!(
        pin_effect_target_outcome(&f.store, &current, &successor, &f.parent, &[])
            .await
            .unwrap(),
        Superseded
    );
    f.assert_selector(&successor, "workspace_effect_target");
    assert_eq!(
        f.store
            .pin_workspace_effect_target(&current, &successor, &f.parent, &[])
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(f.snapshot().await, before);

    update(
        &f.store.workspaces,
        current.id.as_str(),
        doc! {"$unset": {"workspace_effect_target": ""}},
    )
    .await;
    assert_eq!(
        pin_effect_target_outcome(&f.store, &current, &successor, &f.parent, &[])
            .await
            .unwrap(),
        Applied
    );
    let after = f.snapshot().await.0;
    assert_eq!(
        after.get_document("workspace_effect_target").unwrap(),
        &effect_runtime_target(&successor, &f.parent).unwrap()
    );
    f.drop_database().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn uncertain_discard_commit_confirms_the_retained_lease_once() {
    uncertain_workspace_commit_confirms_the_terminal_lease(WorkspaceStatus::Failed).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn uncertain_removal_commit_confirms_the_numbered_lease_once() {
    uncertain_workspace_commit_confirms_the_terminal_lease(WorkspaceStatus::Removed).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn uncertain_initialization_commit_reads_the_ready_workspace_at_the_original_time() {
    uncertain_workspace_commit_confirms_the_terminal_lease(WorkspaceStatus::Ready).await;
}

async fn uncertain_workspace_commit_confirms_the_terminal_lease(terminal: WorkspaceStatus) {
    use crate::store::workspace_prepare_recovery::DISCARDED_INITIALIZATION_LEASE;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::SandboxEventKind;
    use mongodb::options::ReadConcern;
    use std::sync::Condvar;
    use tokio::sync::Notify;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let removing = terminal == WorkspaceStatus::Removed;
    let lease_field = if terminal == WorkspaceStatus::Failed {
        DISCARDED_INITIALIZATION_LEASE
    } else {
        "op_lease"
    };
    let name = format!("workspace_effect_ack_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(uri).await.unwrap();
    let admin = Client::with_options(options.clone()).unwrap();
    options.app_name = Some(name.clone());
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&commands);
    let commit_times = Arc::new(Mutex::new(Vec::new()));
    let observed_times = Arc::clone(&commit_times);
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let release = Arc::clone(&gate);
    let reached = Arc::new(Notify::new());
    let commit_replied = Arc::clone(&reached);
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event)
            if event.command_name == "commitTransaction"
                || event.command.get_str("find").ok() == Some("workspaces") =>
        {
            observed
                .lock()
                .unwrap()
                .push((event.command_name, event.command));
        }
        CommandEvent::Succeeded(event) if event.command_name == "commitTransaction" => {
            if let Ok(at) = event.reply.get_timestamp("operationTime") {
                observed_times.lock().unwrap().push(at);
            }
            if event.reply.contains_key("writeConcernError")
                && observed
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(command, _)| command == "commitTransaction")
                    .count() == 5
            {
                commit_replied.notify_one();
                let (released, _) = release
                    .1
                    .wait_timeout_while(
                        release.0.lock().unwrap(),
                        Duration::from_secs(15),
                        |released| !*released,
                    )
                    .unwrap();
                assert!(*released, "release the commit reply after majority visibility");
            }
        }
        _ => {}
    }));
    let traced = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&traced, &name).await.unwrap();
    let f = Fixture::seed(admin, name, store, Arc::default(), removing, true).await;

    f.store
        .pin_workspace_effect_target(&f.claimed, &f.lease, &f.parent, &[])
        .await
        .unwrap();
    let lease = if terminal == WorkspaceStatus::Ready {
        f.lease.clone()
    } else {
        update(
            &f.store.workspaces,
            f.claimed.id.as_str(),
            doc! {"$set": {
                "op_lease.deadline_at_ms": 1_i64,
                "workspace_operation_claim.deadline_at_ms": 1_i64,
            }},
        )
        .await;
        let (expired, _) = f.store.workspace_operation(&f.claimed).await.unwrap();
        f.store
            .fence_expired_workspace_effect(&f.claimed, &expired)
            .await
            .unwrap();
        let (rollback, _) = f.store.workspace_operation(&f.claimed).await.unwrap();
        assert_eq!(rollback.phase, OpExecPhase::FencingRollback);
        rollback
    };
    let (before, _, _, previous_events) = f.snapshot().await;

    commands.lock().unwrap().clear();
    commit_times.lock().unwrap().clear();
    let admin = f.client.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 5},
            "data": {
                "appName": &f.name,
                "failCommands": ["commitTransaction"],
                "writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "synthetic uncertain Workspace effect commit",
                },
            },
        })
        .await
        .unwrap();
    let store = f.store.clone();
    let claimed = f.claimed.clone();
    let child_id = claimed.id.clone();
    let parent = f.parent.clone();
    let completed = lease.clone();
    let publish = tokio::spawn(async move {
        let now = layer2_core::now_rfc3339();
        match terminal {
            WorkspaceStatus::Ready => {
                let mut initialized = claimed.clone();
                initialized.record_resolved_commit("b".repeat(40)).unwrap();
                store
                    .publish_workspace_initialization(&claimed, &parent, &completed, initialized, &now)
                    .await
            }
            WorkspaceStatus::Removed => {
                store.publish_workspace_removal(&claimed, &parent, &completed, &now).await
            }
            WorkspaceStatus::Failed => {
                store.publish_workspace_initialization_discard(&claimed, &parent, &completed, &now).await
            }
            _ => unreachable!("the fixture publishes a terminal Workspace"),
        }
    });
    // An injected write-concern error can return before replication.
    let peer = f
        .client
        .database(&f.name)
        .collection::<Document>("workspaces");
    let visible = tokio::time::timeout(Duration::from_secs(5), async {
        reached.notified().await;
        while peer
            .find_one(doc! {"_id": child_id.as_str(), "status": terminal.name()})
            .read_concern(ReadConcern::majority())
            .await?
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<(), mongodb::error::Error>(())
    })
    .await;
    *gate.0.lock().unwrap() = true;
    gate.1.notify_one();
    let result = publish.await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let commands = std::mem::take(&mut *commands.lock().unwrap());
    let (stored, _, _, events) = f.snapshot().await;
    f.drop_database().await;

    visible
        .expect("the terminal Workspace must become majority visible")
        .unwrap();
    let confirmed = result
        .unwrap()
        .expect("the uncertain commit must confirm the same durable Workspace");
    assert_eq!(confirmed.status, terminal);
    assert_eq!(
        crate::store::workspaces::read_workspace(&stored).unwrap(),
        confirmed
    );
    assert_eq!(
        stored.get_document(lease_field).unwrap(),
        before.get_document("op_lease").unwrap(),
    );
    assert_eq!(events.len(), previous_events.len() + 1);
    let event = &events.last().unwrap().kind;
    if terminal == WorkspaceStatus::Ready {
        assert!(matches!(event, SandboxEventKind::WorkspaceReady { workspace_id, resolved_commit }
            if workspace_id == &child_id && resolved_commit == &"b".repeat(40)));
        assert!(!stored.contains_key(DISCARDED_INITIALIZATION_LEASE));
    } else if removing {
        assert!(
            matches!(event, SandboxEventKind::WorkspaceRemoved { workspace_id }
            if workspace_id == &child_id)
        );
        assert!(!stored.contains_key(DISCARDED_INITIALIZATION_LEASE));
        assert_eq!(
            stored.get_document("workspace_effect_target").unwrap(),
            before.get_document("workspace_effect_target").unwrap(),
        );
    } else {
        assert!(!stored.contains_key("op_lease"));
        assert!(
            matches!(event, SandboxEventKind::WorkspaceFailed { workspace_id, failure }
            if workspace_id == &child_id
                && failure.class == Workspace::INITIALIZATION_DISCARDED_CLASS)
        );
    }

    let commits: Vec<_> = commands
        .iter()
        .filter(|(command, _)| command == "commitTransaction")
        .map(|(_, document)| document)
        .collect();
    assert_eq!(commits.len(), 5);
    for command in &commits {
        assert_eq!(command.get("lsid"), commits[0].get("lsid"));
        assert_eq!(command.get("txnNumber"), commits[0].get("txnNumber"));
    }
    let readbacks: Vec<_> = commands
        .iter()
        .skip_while(|(command, _)| command != "commitTransaction")
        .filter(|(command, _)| command == "find")
        .map(|(_, document)| document)
        .collect();
    assert_eq!(readbacks.len(), 1);
    let readback = readbacks[0];
    assert_eq!(
        readback
            .get_document("readConcern")
            .unwrap()
            .get_str("level")
            .unwrap(),
        "majority"
    );
    let commit_time = commit_times
        .lock()
        .unwrap()
        .iter()
        .copied()
        .max_by_key(|at| (at.time, at.increment))
        .expect("original Workspace commit operation time");
    assert_eq!(
        readback
            .get_document("readConcern")
            .unwrap()
            .get_timestamp("afterClusterTime")
            .unwrap(),
        commit_time,
    );
    let mut filter = doc! {"_id": child_id.as_str(), "status": terminal.name()};
    filter.insert(format!("{lease_field}.op_id"), &lease.op_id);
    filter.insert(
        format!("{lease_field}.op_fence"),
        i64::try_from(lease.op_fence).unwrap(),
    );
    filter.insert(
        format!("{lease_field}.owner_member"),
        &lease.owner_member,
    );
    assert_eq!(readback.get_document("filter").unwrap(), &filter);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn claimed_workspace_removal_settles_paused_and_retired_parents() {
    use layer2_core::sandbox::{lifecycle::MajorOpKind, SandboxEventKind};

    for status in [SandboxStatus::Paused, SandboxStatus::Retired] {
        let f = Fixture::new(true).await;
        let mut offline = sandbox(
            f.parent.id.as_str(),
            f.parent.owner.as_str(),
            &f.parent.name,
            SandboxStatus::Paused,
            "fixture",
        );
        if status == SandboxStatus::Paused {
            retain_test_home(&mut offline);
        } else {
            offline.status = SandboxStatus::Retired;
            offline.retired_at = Some(NOW.into());
            offline.lifecycle.checkpoints.latest = None;
        }
        offline.validate().unwrap();
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&offline).unwrap();
        if status == SandboxStatus::Paused {
            let lease = ActiveOpLease::successor(
                None,
                "fixture-pause".into(),
                MajorOpKind::PauseSandbox,
                "fixture-member".into(),
                0,
            )
            .unwrap();
            fields.insert(
                "op_lease",
                mongodb::bson::serialize_to_bson(&lease).unwrap(),
            );
        }
        update(
            &f.store.sandboxes,
            f.parent.id.as_str(),
            doc! {"$set": fields},
        )
        .await;
        let fresh = f.store.get_sandbox(&f.parent.id).await.unwrap().unwrap();
        assert_eq!(fresh.status, status);
        assert_eq!(
            fresh.workspace_offline_pause_fence().is_some(),
            status == SandboxStatus::Paused
        );
        let settled = f
            .store
            .settle_offline_workspace_work(&f.claimed, layer2_core::now_rfc3339())
            .await
            .unwrap();
        assert!(settled);
        let (row, parent, tree, events) = f.snapshot().await;
        let removed = crate::store::workspaces::read_workspace(&row).unwrap();
        assert_eq!(removed.status, WorkspaceStatus::Removed);
        assert_eq!(removed.revision, f.claimed.revision + 1);
        assert_eq!(tree.unwrap().get_str("status").unwrap(), "removed");
        assert_eq!(
            events.iter().filter(|event| matches!(&event.kind,
                SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &removed.id
            )).count(),
            1
        );
        if status == SandboxStatus::Paused {
            let paths = parent.get_array("pending_dir_tombstones").unwrap();
            assert!(paths.iter().any(|entry| {
                entry
                    .as_document()
                    .and_then(|row| row.get_str("incarnation_id").ok())
                    == Some(removed.id.as_str())
            }));
        } else {
            assert!(!parent.contains_key("pending_dir_tombstones"));
        }
        assert_eq!(
            f.store
                .settle_offline_workspace_work(&f.claimed, layer2_core::now_rfc3339())
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(f.snapshot().await.3, events);
        f.drop_database().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn uncertain_claimed_offline_removal_requires_the_exact_workspace_readback() {
    for drift in [false, true] {
        verify_uncertain_claimed_offline_removal(drift).await;
    }
}

async fn verify_uncertain_claimed_offline_removal(drift: bool) {
    use layer2_core::sandbox::SandboxEventKind;
    use mongodb::options::{ReadConcern, WriteConcern};
    use std::sync::Condvar;
    use tokio::sync::Notify;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!("claimed_offline_ack_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(uri).await.unwrap();
    let peer = Client::with_options(options.clone()).unwrap();
    options.app_name = Some(name.clone());
    let commands = Arc::new(Mutex::new(Vec::<(String, Document)>::new()));
    let monitor = Arc::clone(&commands);
    let commit_time = Arc::new(Mutex::new(None));
    let observed_commit_time = Arc::clone(&commit_time);
    let reached = Arc::new(Notify::new());
    let commit_replied = Arc::clone(&reached);
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let release = Arc::clone(&gate);
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event)
            if event.command_name == "commitTransaction"
                || event.command.get_str("find").ok() == Some("workspaces") =>
        {
            monitor
                .lock()
                .unwrap()
                .push((event.command_name, event.command));
        }
        CommandEvent::Succeeded(event)
            if event.command_name == "commitTransaction"
                && event.reply.contains_key("writeConcernError")
                && monitor
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(command, _)| command == "commitTransaction")
                    .count()
                    == 5 =>
        {
            *observed_commit_time.lock().unwrap() = event.reply.get_timestamp("operationTime").ok();
            commit_replied.notify_one();
            let (released, _) = release
                .1
                .wait_timeout_while(
                    release.0.lock().unwrap(),
                    Duration::from_secs(15),
                    |released| !*released,
                )
                .unwrap();
            assert!(*released, "release the commit reply after the readback is ready");
        }
        _ => {}
    }));
    let traced = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&traced, &name).await.unwrap();
    let f = Fixture::seed(peer.clone(), name, store, Arc::default(), true, true).await;
    let mut retired = sandbox(
        f.parent.id.as_str(),
        f.parent.owner.as_str(),
        &f.parent.name,
        SandboxStatus::Paused,
        "fixture",
    );
    retired.status = SandboxStatus::Retired;
    retired.retired_at = Some(NOW.into());
    retired.lifecycle.checkpoints.latest = None;
    retired.validate().unwrap();
    let fields = crate::store::sandboxes::sandbox_replacement_fields(&retired).unwrap();
    update(&f.store.sandboxes, retired.id.as_str(), doc! {"$set": fields}).await;
    let (_, _, _, previous_events) = f.snapshot().await;
    commands.lock().unwrap().clear();

    let admin = peer.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 5},
            "data": {
                "appName": &f.name,
                "failCommands": ["commitTransaction"],
                "writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "synthetic uncertain claimed offline removal",
                },
            },
        })
        .await
        .unwrap();
    let store = f.store.clone();
    let claimed = f.claimed.clone();
    let worker = tokio::spawn(async move {
        store
            .settle_offline_workspace_work(&claimed, layer2_core::now_rfc3339())
            .await
    });
    let rows = peer.database(&f.name).collection::<Document>("workspaces");
    let visible = tokio::time::timeout(Duration::from_secs(5), async {
        reached.notified().await;
        while rows
            .find_one(doc! {"_id": f.claimed.id.as_str(), "status": "removed"})
            .read_concern(ReadConcern::majority())
            .await?
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if drift {
            let changed = rows
                .update_one(
                    doc! {"_id": f.claimed.id.as_str(), "status": "removed"},
                    doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
                )
                .write_concern(WriteConcern::majority())
                .await?;
            assert_eq!(changed.modified_count, 1);
        }
        Ok::<(), mongodb::error::Error>(())
    })
    .await;
    *gate.0.lock().unwrap() = true;
    gate.1.notify_one();
    let result = worker.await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let commands = std::mem::take(&mut *commands.lock().unwrap());
    let (row, _, _, events) = f.snapshot().await;
    let claimed_id = f.claimed.id.clone();
    let claimed_revision = f.claimed.revision;
    f.drop_database().await;

    visible.expect("the offline removal must become majority visible").unwrap();
    let removed = crate::store::workspaces::read_workspace(&row).unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert_eq!(removed.revision, claimed_revision + 1 + u64::from(drift));
    if drift {
        assert!(matches!(result.unwrap(), Err(SandboxStoreError::Unavailable(detail))
            if detail.starts_with("workspace removal admission commit remained unknown:")));
    } else {
        assert_eq!(result.unwrap(), Ok(true));
    }
    assert!(events.starts_with(&previous_events));
    let [event] = &events[previous_events.len()..] else {
        panic!("expected one WorkspaceRemoved event");
    };
    assert_eq!(event.kind, SandboxEventKind::WorkspaceRemoved { workspace_id: claimed_id.clone() });
    let first_commit = commands.iter().position(|(command, _)| command == "commitTransaction").unwrap();
    let tail = &commands[first_commit..];
    assert_eq!(tail.len(), 6, "expected five commits and one exact readback");
    let first = &tail[0].1;
    for (name, command) in &tail[..5] {
        assert_eq!(name, "commitTransaction");
        assert_eq!(command.get("lsid"), first.get("lsid"));
        assert_eq!(command.get("txnNumber"), first.get("txnNumber"));
    }
    let (read_name, readback) = &tail[5];
    assert_eq!(read_name, "find");
    assert_eq!(readback.get_document("filter").unwrap(), &doc! {"_id": claimed_id.as_str()});
    assert!(!readback.contains_key("autocommit"));
    let commit_time = commit_time.lock().unwrap().expect("commit reply must record its operation time");
    let concern = readback.get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "majority");
    let lower_bound = concern.get_timestamp("afterClusterTime").unwrap();
    assert!(
        (lower_bound.time, lower_bound.increment) >= (commit_time.time, commit_time.increment),
        "the exact Workspace lookup must observe at least the commit reply time"
    );
}
