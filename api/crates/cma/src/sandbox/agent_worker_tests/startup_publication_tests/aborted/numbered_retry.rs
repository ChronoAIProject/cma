use super::*;
use crate::sandbox::agent_worker::support::lifecycle_failure::AgentStartupWrites;
use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::StartupOnly;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady};
use layer2_core::sandbox::{
    AgentLogEntry, AgentTitle, AgentTitleSource, AgentTitleStore, SetAgentTitleOutcome,
};
use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompleteRequest, RuntimeIdentity, WorktreeTarget,
};
use layer3_adapter::AgentHomeRequest;
use mongodb::event::command::CommandEvent;
use mongodb::event::EventHandler;

const ATTEMPTS: usize = 5;
const TRANSIENT: &str = "TransientTransactionError";

#[derive(Clone, Copy)]
pub(super) enum Failure {
    RepeatedAbort,
    MetadataConflict,
    ParentRetirement,
    OwnerEpochChanged,
    ExpiredBeforePublication,
    ExpiresAfterAbort,
    Nonretryable(i32),
    UnknownCommit,
}

impl Failure {
    fn pauses_abort(self) -> bool {
        matches!(
            self,
            Self::MetadataConflict
                | Self::ParentRetirement
                | Self::OwnerEpochChanged
                | Self::ExpiresAfterAbort
        )
    }
}

#[derive(Default)]
struct Trace {
    target: Option<AgentId>,
    attempts: Vec<(Document, i64)>,
    commits: Vec<(Document, i64)>,
}

async fn claim_fixture(fixture: &Fixture, agent: &Agent) -> AgentStartupClaim {
    let authority = fixture.authority(agent).await;
    let shard_id = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: &authority.token.instance_id,
        protocol: authority.token.protocol,
        buckets: &[shard_id],
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id,
        placement_revision: scope.placement_revision,
    };
    authority
        .run(
            fixture
                .store()
                .claim_in(&scope, &candidate, SystemTime::now(), None),
        )
        .await
        .unwrap()
        .unwrap_or_else(|error| panic!("numbered claim failed: {}", error.store_error))
        .expect("startup admitted with exact parent and owner")
}

async fn open_fixture(
    fixture: &Fixture,
    client: Client,
    claim: &AgentStartupClaim,
) -> AgentStartupReady {
    let h = &fixture.harness;
    let key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    let options = crate::sandbox::runtime_options(&claim.agent, &claim.sandbox, &claim.worktree);
    let home = AgentHomeRequest::new(
        &key,
        options,
        &claim.agent.profile.content.system_prompt,
        Vec::new(),
    );
    let payload = render_open_agent_plan(
        &home,
        WorktreeTarget {
            workspace: claim.workspace.name.clone(),
            name: claim.worktree.name.clone(),
        },
        claim.workspace.resolved_commit.clone().unwrap(),
        &CodexConfig::default(),
    )
    .unwrap();
    let digest = layer2_core::profiles::content_digest(&payload).unwrap();
    let authority = fixture.authority(&claim.agent).await;
    let writes = AgentStartupWrites::new(
        client,
        fixture.database.collection("agents"),
        Arc::new(StartupOnly),
        h.store.agent_ownership.as_ref().unwrap().clone(),
    );
    authority
        .run(async {
            writes
                .pin_fixture_startup_open(claim, &payload)
                .await
                .unwrap();
            let status = h.adapter.runtime_status(&h.runtime).await.unwrap();
            let request = OpenAgentCompleteRequest::new_v4(
                claim.lease.op_fence,
                payload,
                MutationProvenance {
                    originating_fence: claim.lease.originating_fence(),
                    runtime: RuntimeIdentity {
                        sandbox_id: status.sandbox_id,
                        generation: status.generation,
                        home_identity: status.home_identity,
                        boot_id: status.boot_id,
                    },
                    workspace_id: Some(claim.workspace.id.to_string()),
                },
            );
            let reply = h
                .adapter
                .open_agent_complete(&h.runtime, &request)
                .await
                .unwrap();
            assert_eq!(reply.authority_fence, claim.lease.op_fence);
            assert_eq!(reply.receipt.rt_op_id, key);
            assert_eq!(
                reply.receipt.resources.agent_id.as_str(),
                claim.agent.id.as_str()
            );
            assert_eq!(reply.receipt.resources.worktree_path, claim.worktree.path);
            AgentStartupReady {
                agent_id: claim.agent.id.clone(),
                open_request_sha256: digest,
                authority_fence: claim.lease.op_fence,
                runtime_generation: 1,
                conversation_id: reply.receipt.conversation_id.to_string(),
                worktree_path: reply.receipt.resources.worktree_path,
                worktree_branch: reply.receipt.resources.branch,
                worktree_base_commit: reply.receipt.resources.base_commit,
                effect_key: key,
            }
        })
        .await
        .unwrap()
}

fn trace_transactions(
    trace: Arc<Mutex<Trace>>,
    aborts: Option<mpsc::UnboundedSender<std::sync::mpsc::SyncSender<()>>>,
) -> EventHandler<CommandEvent> {
    EventHandler::callback(move |event| {
        let CommandEvent::Started(started) = event else {
            return;
        };
        let command = &started.command;
        let mut trace = trace.lock().unwrap();
        let Some(target) = trace.target.as_ref() else {
            return;
        };
        let (Ok(session), Ok(number)) =
            (command.get_document("lsid"), command.get_i64("txnNumber"))
        else {
            return;
        };
        let transaction = (session.clone(), number);
        if command.get_str("find").ok() == Some("agents")
            && command.get_str("comment").ok() == Some("lifecycle.read_fence")
            && command.get_bool("startTransaction").ok() == Some(true)
            && command
                .get_document("filter")
                .and_then(|filter| filter.get_str("_id"))
                .ok()
                == Some(target.as_str())
        {
            trace.attempts.push(transaction);
            return;
        }
        if !trace.attempts.contains(&transaction) {
            return;
        }
        if started.command_name == "commitTransaction" {
            trace.commits.push(transaction);
            return;
        }
        if started.command_name == "abortTransaction" {
            drop(trace);
            if let Some(aborts) = &aborts {
                let (release, released) = std::sync::mpsc::sync_channel(1);
                if aborts.send(release).is_ok() {
                    released
                        .recv_timeout(Duration::from_secs(5))
                        .expect("release aborted transaction");
                }
            }
        }
    })
}

async fn expire(database: &mongodb::Database, claim: &AgentStartupClaim, expected: &mut Agent) {
    assert_eq!(
        database
            .collection::<Document>("agents")
            .update_one(
                doc! {"_id": claim.agent.id.as_str(), "op_lease.op_id": &claim.lease.op_id},
                doc! {"$set": {"op_lease.lease_until_ms": 1_i64}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let mut expired = claim.lease.clone();
    expired.lease_until_ms = 1;
    expected.hydrate_operation_lease(Some(expired));
}

async fn check_owner_title_during_abort(
    store: &MongoSandboxStore,
    expected: &mut Agent,
    before_title: u64,
    attempt: usize,
) {
    let title = AgentTitle::new(format!("Owner title {attempt}")).unwrap();
    let set_at = rfc3339_at(SystemTime::now());
    let outcome = store
        .set_user_agent_title(&expected.id, &title, set_at.clone())
        .await
        .unwrap();

    // The initial title is write-once while the Agent is still Starting.
    if attempt == 0 {
        assert_eq!(outcome, SetAgentTitleOutcome::Set);
        expected.title = Some(title.as_str().to_owned());
        expected.updated_at = set_at;
        expected.revision += 1;
        expected.conversation.last_seq += 1;
    } else {
        assert_eq!(outcome, SetAgentTitleOutcome::AlreadySet);
    }
    let current = store.get_agent(&expected.id).await.unwrap().unwrap();
    assert_eq!(&current, &*expected);
    assert_eq!(
        store
            .agent_log(&expected.id, before_title, 2)
            .await
            .unwrap(),
        vec![AgentLogEntry {
            agent_id: expected.id.clone(),
            seq: expected.conversation.last_seq,
            appended_at: expected.updated_at.clone(),
            kind: AgentLogKind::TitleSet {
                title: expected.title.clone().unwrap(),
                source: AgentTitleSource::User.as_str().into(),
            },
        }]
    );
}

pub(super) async fn exercise(failure: Failure) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let outside = Client::with_uri_str(&uri).await.unwrap();
    let admin = outside.database("admin");
    let (aborts, mut aborted) = mpsc::unbounded_channel();
    let trace = Arc::new(Mutex::new(Trace::default()));
    let app = format!("numbered-ready-retry-{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    options.command_event_handler = Some(trace_transactions(
        trace.clone(),
        failure.pauses_abort().then_some(aborts),
    ));
    let client = Client::with_options(options).unwrap();
    let fixture = Fixture::new(client.clone()).await;
    // The title edit must commit while the Ready writer's failpoint client is paused.
    let title_store = if matches!(failure, Failure::MetadataConflict) {
        Some(
            MongoSandboxStore::open(&outside, fixture.database.name())
                .await
                .unwrap(),
        )
    } else {
        None
    };
    let agent = fixture
        .admit("numbered-ready-retry", Some("Keep the admitted input"))
        .await;
    let claim = claim_fixture(&fixture, &agent).await;
    let proof = open_fixture(&fixture, client, &claim).await;
    let command = fixture.command(&agent).await.unwrap();
    let mut expected = fixture.stored(&agent.id).await;
    let before_title = expected.conversation.last_seq;
    let database = outside.database(fixture.database.name());
    if matches!(failure, Failure::ExpiredBeforePublication) {
        expire(&database, &claim, &mut expected).await;
    }

    let (name, error_code, labels) = match failure {
        Failure::UnknownCommit => (
            "commitTransaction",
            112,
            vec!["UnknownTransactionCommitResult"],
        ),
        Failure::Nonretryable(code) => ("update", code, vec![]),
        _ => ("update", 112, vec![TRANSIENT]),
    };
    // The next attempt must reach parent validation after the competing retirement.
    let injected_failures = if matches!(
        failure,
        Failure::ParentRetirement | Failure::OwnerEpochChanged
    ) {
        1_i32
    } else {
        32_i32
    };
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": injected_failures},
            "data": {"failCommands": [name], "appName": &app,
                "errorCode": error_code, "errorLabels": labels},
        })
        .await
        .unwrap();
    trace.lock().unwrap().target = Some(agent.id.clone());
    let authority = fixture.authority(&agent).await;
    let publish = tokio::spawn({
        let store = fixture.harness.store.clone();
        let claim = claim.clone();
        async move {
            authority
                .run(store.publish_startup_ready(&claim, &proof, &rfc3339_at(SystemTime::now())))
                .await
                .expect("startup publication still has receiver ownership")
        }
    });

    let edits = match failure {
        Failure::MetadataConflict => ATTEMPTS,
        Failure::ParentRetirement | Failure::OwnerEpochChanged | Failure::ExpiresAfterAbort => 1,
        _ => 0,
    };
    for attempt in 0..edits {
        let release = tokio::time::timeout(Duration::from_secs(5), aborted.recv())
            .await
            .expect("production transaction abort")
            .unwrap();
        match failure {
            Failure::MetadataConflict => {
                let store = title_store.as_ref().expect("outside title store");
                check_owner_title_during_abort(store, &mut expected, before_title, attempt).await;
            }
            Failure::ParentRetirement => {
                assert_eq!(
                    database
                        .collection::<Document>("sandboxes")
                        .update_one(
                            doc! {"_id": agent.sandbox_id.as_str(), "status": "active"},
                            doc! {"$set": {"status": "retiring", "record.status": "retiring"}},
                        )
                        .await
                        .unwrap()
                        .matched_count,
                    1
                );
            }
            Failure::OwnerEpochChanged => {
                let epoch = i64::try_from(claim.receiver_epoch.unwrap()).unwrap();
                assert_eq!(
                    database
                        .collection::<Document>("cma_agent_manager_owners")
                        .update_one(
                            doc! {"_id": agent.id.as_str(), "epoch": epoch},
                            doc! {"$inc": {"epoch": 1_i64}}
                        )
                        .await
                        .unwrap()
                        .modified_count,
                    1
                );
            }
            Failure::ExpiresAfterAbort => expire(&database, &claim, &mut expected).await,
            _ => unreachable!("only competing writes pause a transaction"),
        }
        if attempt + 1 == edits {
            aborted.close();
        }
        release.send(()).unwrap();
    }
    let result = tokio::time::timeout(Duration::from_secs(12), publish)
        .await
        .expect("numbered publication remains bounded")
        .unwrap();
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let (attempts, commits) = {
        let mut trace = trace.lock().unwrap();
        (
            std::mem::take(&mut trace.attempts),
            std::mem::take(&mut trace.commits),
        )
    };
    match failure {
        Failure::RepeatedAbort | Failure::MetadataConflict => {
            assert_eq!(
                result,
                Err(SandboxStoreError::Unavailable(
                    crate::store::agent_worker_transaction::startup_transaction::WRITE_CONFLICT
                        .into()
                ))
            );
            assert!(attempts.len() > ATTEMPTS);
            assert!(commits.is_empty());
        }
        Failure::ParentRetirement
        | Failure::OwnerEpochChanged
        | Failure::ExpiredBeforePublication
        | Failure::ExpiresAfterAbort => {
            assert_eq!(result.unwrap(), AgentStartupPublication::Superseded);
            assert_eq!(
                attempts.len(),
                if matches!(failure, Failure::ExpiredBeforePublication) {
                    1
                } else {
                    2
                }
            );
            assert!(commits.is_empty());
        }
        Failure::Nonretryable(code) => {
            assert!(
                matches!(result, Err(SandboxStoreError::Unavailable(ref reason)) if reason.contains(&code.to_string()))
            );
            assert_eq!(attempts.len(), 1);
            assert!(commits.is_empty());
        }
        Failure::UnknownCommit => {
            assert_eq!(result.unwrap(), AgentStartupPublication::Unresolved);
            assert_eq!(attempts.len(), 2, "one write transaction and one readback");
            assert!(commits.len() >= 2);
            assert!(commits.iter().all(|commit| commit == &attempts[0]));
        }
    }
    assert_eq!(fixture.stored(&agent.id).await, expected);
    assert_eq!(fixture.command(&agent).await.unwrap(), command);
    assert_eq!(fixture.open_calls(), 1);
    assert!(fixture.wake.is_empty());
    assert!(fixture.harness.backend.prompt_acceptances().is_empty());
    fixture.database.drop().await.unwrap();
}
