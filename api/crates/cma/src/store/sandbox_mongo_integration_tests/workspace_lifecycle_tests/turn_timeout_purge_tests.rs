use futures_util::TryStreamExt as _;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::turn_timeout::approval::{
    ApprovalClockBounds, ApprovalLimits, ApprovalOperationBinding, PendingApprovalReceipt,
};
use layer2_core::sandbox::turn_timeout::{TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause};

use super::*;

const ACTION_ID: &str = "712993f5-ce84-4605-91f9-1f61a9b644ab";

fn stopped_agent(sandbox: &Sandbox, workspace: &Workspace, suffix: &str) -> (Worktree, Agent) {
    let (mut wt, mut ag) = worktree_and_agent(&sandbox.id);
    wt.id = WorktreeId(format!("wkt_{suffix}"));
    wt.workspace_id = workspace.id.clone();
    wt.name = format!("wt-{suffix}");
    wt.path = format!("/home/cma/project/.worktrees/wt-{suffix}");
    wt.branch = format!("cma/wt-{suffix}");
    ag.id = AgentId(format!("agt_{suffix}"));
    ag.worktree_id = wt.id.clone();
    ag.workspace_id = workspace.id.clone();
    ag.creation_key = format!("create-{suffix}");
    ag.status = AgentStatus::Stopped;
    ag.ready_at = Some(NOW.into());
    ag.stopped_at = Some(NOW.into());
    ag.stop_reason = Some(AgentStopReason::SandboxRetired);
    ag.work = AgentWorkState::settled(NOW.into());
    ag.conversation.conversation_id = Some(format!("conv-{suffix}"));
    ag.conversation.runtime_generation = Some(2);
    wt.agent_id = Some(ag.id.clone());
    (wt, ag)
}

fn binding_for(agent: &Agent) -> TurnTimeoutBinding {
    let conversation_id = agent.conversation.conversation_id.clone().unwrap();
    let runtime_generation = agent.conversation.runtime_generation.unwrap();
    TurnTimeoutBinding {
        agent_id: agent.id.clone(),
        creation_key: agent.creation_key.clone(),
        creation_fingerprint: agent.creation_fingerprint.clone(),
        command_id: AgentCommandId(format!("cmd_{}", agent.id)),
        turn_sequence: 1,
        operation_sequence: 1,
        runtime_generation,
        runtime_boot: "b".repeat(32),
        conversation_id: conversation_id.clone(),
        prompt_id: layer3_adapter::PromptIdentity::new(&conversation_id, runtime_generation, 1)
            .as_str()
            .into(),
    }
}

fn armed_service_timeout(agent: &Agent) -> TurnTimeout {
    TurnTimeout::admit_timeout(
        binding_for(agent),
        ACTION_ID.into(),
        TurnTimeoutCause::ServiceDeadline,
        1_000,
        301_000,
    )
    .unwrap()
}

fn dormant_approval_timeout(agent: &Agent) -> TurnTimeout {
    TurnTimeout::admit_approval(
        binding_for(agent),
        ACTION_ID.into(),
        ApprovalLimits::default(),
        ApprovalClockBounds {
            offset_min_ms: 0,
            offset_max_ms: 0,
            valid_until_ms: 901_000,
        },
        1_000,
    )
    .unwrap()
}

fn armed_approval_timeout(agent: &Agent) -> TurnTimeout {
    let op = ApprovalOperationBinding {
        operation_id: "op-approval".into(),
        model_attempt_id: "attempt-1".into(),
        provider: "external".into(),
        authority_digest: "e".repeat(64),
    };
    let registered = dormant_approval_timeout(agent)
        .register_approval_operation(1, op.clone(), 1_000)
        .unwrap();
    let receipt = PendingApprovalReceipt {
        binding: op,
        review_id: "review-1".into(),
        revision: 1,
        created_at_ms: 1_000,
        expires_at_ms: 901_000,
    };
    registered
        .observe_pending_approval(registered.revision(), &receipt, 2_000)
        .unwrap()
}

fn terminal_timeout(agent: &Agent) -> TurnTimeout {
    armed_service_timeout(agent).expire(1, 301_000).unwrap()
}

fn superseded_timeout(agent: &Agent) -> TurnTimeout {
    armed_service_timeout(agent).supersede(1).unwrap()
}

async fn retain_turn_policy_floor(client: &Client, store: &MongoSandboxStore) {
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    crate::store::turn_timeouts::floor::retain(store, &mut session)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
}

async fn seed_retired_hierarchy(
    store: &MongoSandboxStore,
    sandbox_id: &str,
    agents: Vec<(Worktree, Agent)>,
) -> (Sandbox, Workspace) {
    let parent = retired_sandbox(sandbox_id);
    store.create_sandbox(parent.clone()).await.unwrap();
    store
        .append_sandbox_event(&parent.id, NOW.into(), SandboxEventKind::Created)
        .await
        .unwrap();
    let ws = workspace(&parent, &format!("wks_{sandbox_id}"), sandbox_id);
    // This hierarchy represents children retained after the parent retired.
    store
        .workspaces
        .insert_one(crate::store::workspaces::workspace_document(&ws).unwrap())
        .await
        .unwrap();
    store
        .checkpoints
        .insert_one(doc! { "_id": format!("chk_{sandbox_id}"), "sandbox_id": parent.id.as_str() })
        .await
        .unwrap();
    for (wt, ag) in agents {
        store.create_worktree(wt).await.unwrap();
        let row = crate::store::agents::agent_document(&ag).unwrap();
        store.agents.insert_one(row).await.unwrap();
        store
            .agent_log
            .insert_one(doc! {
                "_id": format!("log_{}", ag.id),
                "agent_id": ag.id.as_str(),
            })
            .await
            .unwrap();
    }
    (parent, ws)
}

async fn snapshot(client: &Client, db_name: &str) -> Vec<(String, Vec<Document>)> {
    let db = client.database(db_name);
    let mut out = Vec::new();
    for name in [
        SANDBOXES,
        WORKSPACES,
        WORKTREES,
        AGENTS,
        AGENT_LOG,
        SANDBOX_EVENTS,
        CHECKPOINTS,
        SANDBOX_CREDENTIALS,
    ] {
        let rows = db
            .collection::<Document>(name)
            .find(doc! {})
            .sort(doc! { "_id": 1 })
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        out.push((name.into(), rows));
    }
    out
}

async fn assert_hierarchy_absent(store: &MongoSandboxStore, sandbox_id: &str, agent_ids: &[&str]) {
    let checks = [
        (&store.sandboxes, doc! { "_id": sandbox_id }),
        (&store.workspaces, doc! { "sandbox_id": sandbox_id }),
        (&store.worktrees, doc! { "sandbox_id": sandbox_id }),
        (
            &store.agents,
            doc! { "$or": [{ "sandbox_id": sandbox_id }, { "record.sandbox_id": sandbox_id }] },
        ),
        (&store.agent_log, doc! { "agent_id": { "$in": agent_ids } }),
        (&store.sandbox_events, doc! { "sandbox_id": sandbox_id }),
        (&store.checkpoints, doc! { "sandbox_id": sandbox_id }),
    ];
    for (collection, filter) in checks {
        assert_eq!(collection.count_documents(filter).await.unwrap(), 0);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retired_sandbox_purge_allows_absent_terminal_and_superseded_turn_timeouts_and_keeps_floor()
{
    let (client, name) = database("purge_turn_timeout_ok").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    retain_turn_policy_floor(&client, &store).await;

    let target_tpl = retired_sandbox("sbx_purge_closed");
    let target_ws_tpl = workspace(&target_tpl, "wks_sbx_purge_closed", "sbx_purge_closed");
    let (wt_none, ag_none) = stopped_agent(&target_tpl, &target_ws_tpl, "none");
    let (wt_term, mut ag_term) = stopped_agent(&target_tpl, &target_ws_tpl, "term");
    ag_term.conversation.turn_timeout = Some(terminal_timeout(&ag_term));
    let (wt_sup, mut ag_sup) = stopped_agent(&target_tpl, &target_ws_tpl, "sup");
    ag_sup.conversation.turn_timeout = Some(superseded_timeout(&ag_sup));
    let (wt_app_sup, mut ag_app_sup) = stopped_agent(&target_tpl, &target_ws_tpl, "app_sup");
    let armed_app = armed_approval_timeout(&ag_app_sup);
    ag_app_sup.conversation.turn_timeout = Some(armed_app.supersede(armed_app.revision()).unwrap());

    let (target, _) = seed_retired_hierarchy(
        &store,
        "sbx_purge_closed",
        vec![
            (wt_none, ag_none.clone()),
            (wt_term, ag_term.clone()),
            (wt_sup, ag_sup.clone()),
            (wt_app_sup, ag_app_sup.clone()),
        ],
    )
    .await;

    // An unrelated retired Sandbox with an open Armed timeout must remain untouched.
    let other_tpl = retired_sandbox("sbx_unrelated_open");
    let other_ws_tpl = workspace(&other_tpl, "wks_sbx_unrelated_open", "sbx_unrelated_open");
    let (wt_other, mut ag_other) = stopped_agent(&other_tpl, &other_ws_tpl, "other_armed");
    ag_other.conversation.turn_timeout = Some(armed_service_timeout(&ag_other));
    let (other, _) = seed_retired_hierarchy(
        &store,
        "sbx_unrelated_open",
        vec![(wt_other, ag_other.clone())],
    )
    .await;

    store
        .purge_sandbox(&target.id, target.revision, NOW)
        .await
        .unwrap();

    assert_hierarchy_absent(
        &store,
        target.id.as_str(),
        &[
            ag_none.id.as_str(),
            ag_term.id.as_str(),
            ag_sup.id.as_str(),
            ag_app_sup.id.as_str(),
        ],
    )
    .await;
    assert!(store.get_sandbox(&other.id).await.unwrap().is_some());
    assert!(store.get_agent(&ag_other.id).await.unwrap().is_some());
    // The retained rollback floor stays untouched after purging the retired Sandbox.
    crate::store::turn_timeouts::floor::verify(&client.database(&name))
        .await
        .unwrap();
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retired_sandbox_purge_refuses_open_null_malformed_and_mismatched_turn_timeouts() {
    let cases = [
        "armed_service",
        "armed_approval",
        "dormant_approval",
        "explicit_null",
        "malformed_string",
        "malformed_unknown_field",
        "malformed_version",
        "non_document_conversation",
        "missing_record",
        "mismatched_agent_id",
        "mismatched_creation_key",
        "mismatched_creation_fingerprint",
        "mismatched_runtime_generation",
        "top_matches_record_disagrees_terminal",
        "top_matches_record_disagrees_absent",
        "top_disagrees_record_matches_terminal",
        "top_disagrees_record_matches_absent",
        "top_missing_record_matches",
    ];

    for case in cases {
        let (client, name) = database("purge_turn_timeout_refuse").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let tpl = retired_sandbox("sbx_refuse");
        let ws_tpl = workspace(&tpl, "wks_sbx_refuse", "sbx_refuse");
        let (wt, mut ag) = stopped_agent(&tpl, &ws_tpl, "refuse");
        match case {
            "armed_service" => ag.conversation.turn_timeout = Some(armed_service_timeout(&ag)),
            "armed_approval" => ag.conversation.turn_timeout = Some(armed_approval_timeout(&ag)),
            "dormant_approval" => {
                ag.conversation.turn_timeout = Some(dormant_approval_timeout(&ag));
            }
            "top_matches_record_disagrees_absent"
            | "top_disagrees_record_matches_absent"
            | "top_missing_record_matches" => {}
            _ => ag.conversation.turn_timeout = Some(terminal_timeout(&ag)),
        }
        let (parent, _) =
            seed_retired_hierarchy(&store, "sbx_refuse", vec![(wt, ag.clone())]).await;

        let patch = match case {
            "armed_service" | "armed_approval" | "dormant_approval" => None,
            "explicit_null" => {
                Some(doc! { "$set": { "record.conversation.turn_timeout": Bson::Null } })
            }
            "malformed_string" => {
                Some(doc! { "$set": { "record.conversation.turn_timeout": "not-a-timeout" } })
            }
            "malformed_unknown_field" => Some(doc! {
                "$set": { "record.conversation.turn_timeout.unknown_field": true }
            }),
            "malformed_version" => {
                Some(doc! { "$set": { "record.conversation.turn_timeout.version": 2_i64 } })
            }
            "non_document_conversation" => {
                Some(doc! { "$set": { "record.conversation": Bson::Null } })
            }
            "missing_record" => Some(doc! { "$unset": { "record": "" } }),
            "mismatched_agent_id" => Some(doc! {
                "$set": { "record.conversation.turn_timeout.binding.agent_id": "agt_other" }
            }),
            "mismatched_creation_key" => Some(doc! {
                "$set": { "record.conversation.turn_timeout.binding.creation_key": "other-key" }
            }),
            "mismatched_creation_fingerprint" => Some(doc! {
                "$set": { "record.conversation.turn_timeout.binding.creation_fingerprint": "f".repeat(64) }
            }),
            "mismatched_runtime_generation" => Some(doc! {
                "$set": { "record.conversation.turn_timeout.binding.runtime_generation": 99_i64 }
            }),
            "top_matches_record_disagrees_terminal" | "top_matches_record_disagrees_absent" => {
                Some(doc! { "$set": { "record.sandbox_id": "sbx_other" } })
            }
            "top_disagrees_record_matches_terminal" | "top_disagrees_record_matches_absent" => {
                Some(doc! { "$set": { "sandbox_id": "sbx_other" } })
            }
            "top_missing_record_matches" => Some(doc! { "$unset": { "sandbox_id": "" } }),
            _ => unreachable!(),
        };
        if let Some(update) = patch {
            store
                .agents
                .update_one(doc! { "_id": ag.id.as_str() }, update)
                .await
                .unwrap();
        }

        let before = snapshot(&client, &name).await;
        assert_eq!(
            store.purge_sandbox(&parent.id, parent.revision, NOW).await,
            Err(SandboxStoreError::Conflict),
            "case {case} must refuse purge"
        );
        assert_eq!(
            snapshot(&client, &name).await,
            before,
            "case {case} must leave every collection untouched"
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn interrupted_retired_sandbox_purge_with_terminal_timeout_retries_cleanly() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .or_else(|_| std::env::var("CHRONO_TEST_MONGODB_URI"))
        .expect("MongoDB replica set URI must be configured");
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let app = format!("purge-timeout-retry-{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let purger_client = Client::with_options(options).unwrap();
    let name = format!(
        "cma_804_purge_timeout_retry_{}_{}",
        std::process::id(),
        DATABASE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let store = MongoSandboxStore::open(&admin, &name).await.unwrap();
    let purger = MongoSandboxStore::open(&purger_client, &name)
        .await
        .unwrap();
    retain_turn_policy_floor(&admin, &store).await;

    // Seed two retired Sandboxes with Terminal turn timeouts plus an unrelated Sandbox.
    let first_tpl = retired_sandbox("sbx_retry_external");
    let first_ws = workspace(&first_tpl, "wks_sbx_retry_external", "sbx_retry_external");
    let (wt_first, mut ag_first) = stopped_agent(&first_tpl, &first_ws, "retry_ext");
    ag_first.conversation.turn_timeout = Some(terminal_timeout(&ag_first));
    let (first, _) = seed_retired_hierarchy(
        &store,
        "sbx_retry_external",
        vec![(wt_first, ag_first.clone())],
    )
    .await;

    let second_tpl = retired_sandbox("sbx_retry_transient");
    let second_ws = workspace(
        &second_tpl,
        "wks_sbx_retry_transient",
        "sbx_retry_transient",
    );
    let (wt_second, mut ag_second) = stopped_agent(&second_tpl, &second_ws, "retry_txn");
    ag_second.conversation.turn_timeout = Some(terminal_timeout(&ag_second));
    let (second, _) = seed_retired_hierarchy(
        &store,
        "sbx_retry_transient",
        vec![(wt_second, ag_second.clone())],
    )
    .await;

    let keep_tpl = retired_sandbox("sbx_keep");
    let keep_ws = workspace(&keep_tpl, "wks_sbx_keep", "sbx_keep");
    let (wt_keep, ag_keep) = stopped_agent(&keep_tpl, &keep_ws, "keep");
    let (keep, _) =
        seed_retired_hierarchy(&store, "sbx_keep", vec![(wt_keep, ag_keep.clone())]).await;

    // Part 1: Non-transient delete failure interrupts the first purge cleanly;
    // rollback leaves zero partial/orphaned child rows, and retrying succeeds.
    let before = snapshot(&admin, &name).await;
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 1_i32 },
            "data": {
                "appName": &app,
                "failCommands": ["delete"],
                "errorCode": 1_i32,
                "errorLabels": [],
            },
        })
        .await
        .unwrap();
    let interrupted = purger.purge_sandbox(&first.id, first.revision, NOW).await;
    admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    assert!(
        matches!(interrupted, Err(SandboxStoreError::Unavailable(_))),
        "interrupted purge must report Unavailable: {interrupted:?}"
    );
    assert_eq!(
        snapshot(&admin, &name).await,
        before,
        "interrupted purge must roll back completely without partial deletions"
    );
    purger
        .purge_sandbox(&first.id, first.revision, NOW)
        .await
        .unwrap();
    assert_hierarchy_absent(&store, first.id.as_str(), &[ag_first.id.as_str()]).await;

    // Part 2: Transient mid-transaction abort retries inside purge_sandbox and commits atomically.
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 1_i32 },
            "data": {
                "appName": &app,
                "failCommands": ["delete"],
                "errorCode": 112_i32,
                "errorLabels": ["TransientTransactionError"],
            },
        })
        .await
        .unwrap();
    let retried = purger.purge_sandbox(&second.id, second.revision, NOW).await;
    admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    retried.expect("transient abort during purge must retry cleanly");
    assert_hierarchy_absent(&store, second.id.as_str(), &[ag_second.id.as_str()]).await;

    // Unrelated Sandbox and retained turn-policy reader floor stay intact.
    assert!(store.get_sandbox(&keep.id).await.unwrap().is_some());
    assert!(store.get_agent(&ag_keep.id).await.unwrap().is_some());
    crate::store::turn_timeouts::floor::verify(&admin.database(&name))
        .await
        .unwrap();
    admin.database(&name).drop().await.unwrap();
}
