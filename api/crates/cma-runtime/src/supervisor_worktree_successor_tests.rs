use super::*;

#[tokio::test]
async fn v4_slot_invalid_environment_leaves_the_operation_key_unadmitted() {
    let fixture = SlotFixture::new().await;
    let valid = fixture.open(1, 'a', "1");
    let mut invalid = fixture.open(1, 'a', "1");
    invalid
        .request
        .launch
        .env
        .insert("HOME".into(), "/tmp/override".into());
    for _ in 0..2 {
        let response = fixture.post(OPEN_AGENT_COMPLETE_PATH, &invalid).await;
        assert!(!response.status().is_success());
        let failure: serde_json::Value = response.json().await.unwrap();
        assert_eq!(failure["code"], "agent_environment_conflict");
    }
    assert!(!fixture.config.agent_home(SLOT).exists());
    assert!(!fixture
        .config
        .home
        .join("project/.worktrees")
        .join(SLOT)
        .exists());
    let response: OpenAgentCompleteResponse = fixture
        .post(OPEN_AGENT_COMPLETE_PATH, &valid)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response.receipt.rt_op_id, valid.request.rt_op_id);
    fixture.stop(2).await;
}

pub(super) async fn serve_slot_fixture(
    directory: PathBuf,
    config: RuntimeConfig,
    supervisor: Arc<Supervisor>,
) -> SlotFixture {
    *supervisor.phase.write().await = Phase::Credentialed;
    let auth = crate::control_auth::ControlAuth::from_token(TOKEN.into()).unwrap();
    let router = crate::link::router(supervisor.clone()).layer(
        axum::middleware::from_fn_with_state(auth, crate::control_auth::authenticate),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    SlotFixture {
        directory,
        config,
        supervisor,
        client: reqwest::Client::new(),
        address,
        server,
    }
}

pub(super) async fn advance_slot_generation(
    mut fixture: SlotFixture,
    start: impl std::ops::AsyncFn(RuntimeConfig) -> crate::failure::Result<Arc<Supervisor>>,
) -> SlotFixture {
    use std::time::Duration;

    let mut config = fixture.config.clone();
    config.generation += 1;
    let directory = std::mem::take(&mut fixture.directory);
    fixture.server.abort();
    let _ = (&mut fixture.server).await;
    drop(fixture);
    let supervisor = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match start(config.clone()).await {
                Ok(supervisor) => return supervisor,
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "mutation_ledger_writer_held" | "workspace_removal_writer_busy"
                    ) =>
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => panic!("successor startup refused: {error:?}"),
            }
        }
    })
    .await
    .expect("previous ledger worker closes");
    serve_slot_fixture(directory, config, supervisor).await
}

#[tokio::test]
async fn v4_slot_successor_generation_reopens_only_under_its_own_provenance() {
    use crate::supervisor::agent::receipts::SlotBinding;

    let fixture = SlotFixture::new().await;
    let opened = fixture.opened().await.receipt;
    let slot = AgentSlot::new(SLOT);
    let old_binding = SlotBinding::read(&fixture.config, &slot).unwrap().unwrap();
    let previous_open = fixture.open(1, 'a', "1");
    let previous_stop = ControlRequest::StopAgent(fixture.request(
        4,
        4,
        StopAgentPayload {
            rt_op_id: "d".repeat(64),
            slot: AgentSlot::new(SLOT),
        },
    ));
    let home = fixture.config.agent_home(SLOT);
    let profile = std::fs::read(home.join("profile")).unwrap();
    fixture
        .supervisor
        .bridge(SLOT)
        .await
        .unwrap()
        .terminate()
        .await
        .unwrap();

    let fixture = advance_slot_generation(fixture, async |config| {
        Supervisor::start(config, SupervisorBoundary::default()).await
    })
    .await;
    let rejected = fixture.post(OPEN_AGENT_COMPLETE_PATH, &previous_open).await;
    assert!(!rejected.status().is_success());
    assert!(fixture.supervisor.bridge(SLOT).await.is_none());

    let restart = ControlRequest::RestartAgent(fixture.request(
        2,
        2,
        RestartAgentPayload {
            rt_op_id: "b".repeat(64),
            agent: ReopenAgent {
                agent_id: opened.resources.agent_id,
                conversation_id: opened.conversation_id.clone(),
                cwd: opened.resources.worktree_path,
                home: opened.resources.home,
                launch: SlotFixture::launch("1"),
            },
        },
    ));
    let response: ControlResponse = fixture
        .post("/runtime/control", &restart)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(matches!(response, ControlResponse::RestartAgent(receipt)
        if receipt.receipt.reopened.conversation_id == opened.conversation_id));
    let current = fixture.supervisor.bridge(SLOT).await.unwrap();
    assert_eq!(std::fs::read(home.join("profile")).unwrap(), profile);
    assert_eq!(
        std::fs::read(home.join("conversation-effects")).unwrap(),
        b"created\nloaded\n"
    );
    assert!(!fixture
        .post("/runtime/control", &previous_stop)
        .await
        .status()
        .is_success());
    assert!(Arc::ptr_eq(
        &fixture.supervisor.bridge(SLOT).await.unwrap(),
        &current
    ));
    let current_binding = SlotBinding::read(&fixture.config, &slot).unwrap().unwrap();
    old_binding.write(&fixture.config).unwrap();
    let refused = fixture
        .post("/runtime/control", &fixture.stop_request(3))
        .await;
    assert!(!refused.status().is_success());
    assert_eq!(
        refused.json::<serde_json::Value>().await.unwrap()["code"],
        "agent_process_finality_unconfirmed"
    );
    assert!(!current.is_ended());
    current_binding.write(&fixture.config).unwrap();
    fixture.stop(3).await;
}

fn reopen_batch(
    fixture: &SlotFixture,
    fence: u64,
    opened: &OpenAgentCompleteReceipt,
    pending_dir_tombstones: Vec<RetainedDirectoryTombstone>,
) -> FencedRequest<RestoreAndReopenBatchPayload> {
    FencedRequest::new_v4(
        fence,
        RestoreAndReopenBatchPayload {
            rt_op_id: "c".repeat(64),
            credential: CredentialPlan {
                value: cma_runtime_wire::runtime::RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            pending_dir_tombstones,
            agents: vec![ReopenAgent {
                agent_id: opened.resources.agent_id.clone(),
                conversation_id: opened.conversation_id.clone(),
                cwd: opened.resources.worktree_path.clone(),
                home: opened.resources.home.clone(),
                launch: SlotFixture::launch("1"),
            }],
        },
        MutationProvenance {
            workspace_id: None,
            ..fixture.provenance(fence)
        },
    )
}

async fn expect_batch_reopen(
    fixture: &SlotFixture,
    batch: &FencedRequest<RestoreAndReopenBatchPayload>,
    opened: &OpenAgentCompleteReceipt,
) {
    use crate::supervisor::agent::receipts::SlotBinding;

    let reply = fixture.post(RESTORE_AND_REOPEN_BATCH_PATH, batch).await;
    let status = reply.status();
    let body = reply.bytes().await.unwrap();
    assert_eq!(
        status,
        reqwest::StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let reply: RestoreAndReopenBatchResponse = serde_json::from_slice(&body).unwrap();
    let [AgentReopenOutcome::Reopened(reopened)] = reply.receipt.agents.as_slice() else {
        panic!("expected the original Agent to reopen");
    };
    assert_eq!(reopened.agent_id, opened.resources.agent_id);
    assert_eq!(reopened.conversation_id, opened.conversation_id);
    let current = SlotBinding::read(&fixture.config, &opened.resources.agent_id)
        .unwrap()
        .unwrap();
    assert_eq!(current.writer.unwrap().boot, fixture.supervisor.boot_id());
}

/// As PID 1 the supervisor began its PID namespace, so reopening a prior
/// boot's writer needs no namespace scan. An untracked process beside the
/// tracked replacement desktop neither refuses the reopen nor is touched.
#[tokio::test]
#[ignore = "run the test binary as PID 1 in a fresh Linux PID namespace with private procfs"]
async fn v4_pid_one_reopen_needs_no_scan_beside_an_untracked_process() {
    use crate::desktop_process::{
        legacy::LegacyDesktop, tests::child_with_open_output, DesktopSession,
    };
    use crate::supervisor::agent::receipts::SlotBinding;
    use crate::writer_process::process_table;

    assert_eq!(std::process::id(), 1, "test requires its own PID namespace");
    let fixture = SlotFixture::new().await;
    fixture.bootstrap().await;
    let opened = fixture.open_at(2).await.receipt;
    let slot = AgentSlot::new(SLOT);
    let prior = SlotBinding::read(&fixture.config, &slot).unwrap().unwrap();
    assert_eq!(
        prior.writer.as_ref().unwrap().boot,
        fixture.supervisor.boot_id()
    );
    fixture
        .supervisor
        .bridge(SLOT)
        .await
        .unwrap()
        .terminate()
        .await
        .unwrap();

    let boundary = SupervisorBoundary::install().unwrap();
    assert!(boundary.began_pid_namespace());
    boundary.require_no_writers().unwrap();
    let fixture = advance_slot_generation(fixture, async |config| {
        let mut supervisor = Supervisor::prepare_supervisor(config, boundary).await?;
        let (desktop, _) = child_with_open_output().await;
        let inner = Arc::get_mut(&mut supervisor).unwrap();
        inner.desktop_process = Some(DesktopSession::Legacy(Box::new(LegacyDesktop::new(
            desktop,
        ))));
        Supervisor::finish_startup(supervisor).await
    })
    .await;
    let desktop = fixture.supervisor.desktop_process.as_ref().unwrap();
    let tracked = desktop.live_process_identity().unwrap();
    assert_ne!(
        fixture.supervisor.boot_id(),
        prior.writer.as_ref().unwrap().boot
    );

    let (unknown, _output) = child_with_open_output().await;
    let unknown = DesktopSession::Legacy(Box::new(LegacyDesktop::new(unknown)));
    let (unknown_pid, _) = unknown.live_process_identity().unwrap();
    let batch = reopen_batch(&fixture, 3, &opened, Vec::new());
    expect_batch_reopen(&fixture, &batch, &opened).await;
    assert!(process_table()
        .unwrap()
        .values()
        .any(|row| row.session == unknown_pid && !matches!(row.state, 'Z' | 'X')));
    assert_eq!(desktop.live_process_identity(), Some(tracked));
    unknown.shutdown().await;
    fixture.stop(4).await;
    desktop.shutdown().await;
}

/// A boundary recording a PID 1 supervisor stands in for one, so this runs
/// without its own PID namespace. Mutation: drop the `began_pid_namespace`
/// condition at the claim site (no tombstones) or the clearing site
/// (tombstones). The scan then runs in a process that is not PID 1 and
/// refuses the reopen as `agent_process_finality_unconfirmed`.
#[cfg(target_os = "linux")]
async fn reopen_prior_writer_as_namespace_root(tombstone: bool) {
    let fixture = SlotFixture::new().await;
    fixture.bootstrap().await;
    let opened = fixture.open_at(2).await.receipt;
    fixture
        .supervisor
        .bridge(SLOT)
        .await
        .unwrap()
        .terminate()
        .await
        .unwrap();
    let fixture = advance_slot_generation(fixture, async |config| {
        Supervisor::start(config, SupervisorBoundary::pid_namespace_root()).await
    })
    .await;
    // An absent retired workspace: the tombstone selects the clearing site
    // and settles without moving anything.
    let retired = fixture.config.home.join("retired");
    let tombstones = if tombstone {
        vec![RetainedDirectoryTombstone {
            home_identity: HOME_IDENTITY.into(),
            incarnation_id: "retired-workspace".into(),
            path: retired.to_str().unwrap().into(),
        }]
    } else {
        Vec::new()
    };
    let batch = reopen_batch(&fixture, 3, &opened, tombstones);
    expect_batch_reopen(&fixture, &batch, &opened).await;
    fixture.stop(4).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn v4_namespace_root_claims_a_prior_writer_without_a_scan() {
    reopen_prior_writer_as_namespace_root(false).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn v4_namespace_root_clears_a_prior_writer_without_a_scan() {
    reopen_prior_writer_as_namespace_root(true).await;
}

#[tokio::test]
async fn v4_slot_cold_adoption_preserves_an_unclaimed_stage() {
    let fixture = SlotFixture::new().await;
    let opened = fixture.opened().await.receipt;
    fixture.stop(2).await;
    let operation = "c".repeat(64);
    let abandoned = crate::agent_home::staging_path(&fixture.config, SLOT, &operation);
    std::fs::create_dir(&abandoned).unwrap();
    let marker = abandoned.join("fixture");
    std::fs::write(&marker, b"untouched").unwrap();
    let mut resources = fixture.open(3, 'c', "1").request.resources;
    resources.files[0].bytes = b"replacement".to_vec();
    let adoption = ControlRequest::PrepareAgentResources(Box::new(fixture.request(
        3,
        3,
        PrepareAgentResourcesPayload {
            rt_op_id: operation.clone(),
            resources,
            conversation_id: opened.conversation_id.clone(),
            credential: CredentialPlan {
                value: cma_runtime_wire::runtime::RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            launch: SlotFixture::launch("1"),
        },
    )));
    for _ in 0..2 {
        let reply: ControlResponse = fixture
            .post("/runtime/control", &adoption)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            matches!(reply, ControlResponse::PrepareAgentResources(receipt)
            if receipt.receipt.rt_op_id == operation
                && receipt.receipt.conversation_id == opened.conversation_id)
        );
    }
    let home = fixture.config.agent_home(SLOT);
    assert_eq!(std::fs::read(home.join("profile")).unwrap(), b"replacement");
    assert_eq!(
        std::fs::read(home.join("conversation-effects")).unwrap(),
        b"loaded\n"
    );
    assert_eq!(std::fs::read(marker).unwrap(), b"untouched");
    fixture.stop(4).await;
}

#[tokio::test]
async fn v4_slot_stop_checks_the_exact_permit_before_reading_optional_binding() {
    use crate::mutation_ledger::{Descendants, Mutation, MutationLifetime, MutationScope};

    let fixture = SlotFixture::new().await;
    let supervisor = &fixture.supervisor;
    let ledger = supervisor.mutations.mutation_ledger().unwrap();
    let claim = |target: &str, key: &str, scope| Mutation {
        scope,
        action: "stop_agent",
        rt_op_id: key.repeat(64),
        originating_fence: 1,
        fingerprint: [0; 32],
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Runtime {
            boot_id: supervisor.boot_id().into(),
        },
        historical_workspace: Some("project".into()),
        historical_worktree: Some(target.into()),
    };
    let scoped = |slot: &str| MutationScope::AgentSlot {
        workspace: WORKSPACE.into(),
        slot: slot.into(),
    };
    let wrong = ledger
        .admit_mutation(1, claim("other", "e", scoped("other")))
        .await
        .unwrap()
        .unwrap();
    let exact = ledger
        .admit_mutation(1, claim(SLOT, "d", scoped(SLOT)))
        .await
        .unwrap()
        .unwrap();
    let sandbox = ledger
        .admit_mutation(1, claim(SLOT, "f", MutationScope::Sandbox))
        .await
        .unwrap()
        .unwrap();
    for permit in [&wrong, &exact, &sandbox] {
        ledger.begin_mutation(permit).await.unwrap().unwrap();
    }
    let slot = AgentSlot::new(SLOT);
    assert_eq!(
        supervisor
            .stop_owned_slot(&wrong, &slot)
            .await
            .unwrap_err()
            .code,
        "agent_slot_identity_changed"
    );
    supervisor
        .stop_owned_slot(&exact, &slot)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        supervisor
            .stop_agent_effect(
                &sandbox,
                true,
                StopAgentPayload {
                    rt_op_id: "f".repeat(64),
                    slot: slot.clone(),
                }
            )
            .await
            .unwrap_err()
            .code,
        "agent_slot_identity_changed"
    );

    fixture.opened().await;
    assert_eq!(
        supervisor
            .stop_owned_slot(&wrong, &slot)
            .await
            .unwrap_err()
            .code,
        "agent_slot_identity_changed"
    );
    assert!(supervisor.bridge(SLOT).await.is_some());
    fixture.stop(2).await;
}

#[tokio::test]
async fn v4_slot_staging_refuses_replaced_branch_at_the_original_commit() {
    use crate::supervisor::agent::receipts::worktree_stage;
    use crate::supervisor::agent_validation::inspect_staged_worktree;

    let fixture = SlotFixture::new().await;
    let plan = fixture.open(1, 'a', "1").request;
    let operation = &plan.rt_op_id;
    let target = &plan.resources.worktree;
    let repository = fixture.config.home.join(&target.workspace);
    let git = crate::git::GitRunner::new(fixture.config.allow_local_git);
    let base = crate::workspace_source::resolve_commit(&repository, &git, "HEAD")
        .await
        .unwrap();
    let stage = worktree_stage(&fixture.config.home, operation).unwrap();
    let tree = crate::worktree::stage_resource(
        &fixture.config.home,
        fixture.config.allow_local_git,
        target,
        &base,
        operation,
        stage.clone(),
    )
    .await
    .unwrap();
    assert!(
        inspect_staged_worktree(&fixture.config, target, &stage, operation, &base)
            .await
            .unwrap()
            .is_some()
    );

    let reference = format!("refs/heads/{}", tree.branch);
    git.checked(
        &repository,
        ["update-ref", "-d", &reference, &base],
        "remove staged ref",
    )
    .await
    .unwrap();
    git.checked(
        &repository,
        [
            "update-ref",
            "--create-reflog",
            "-m",
            "fixture replacement",
            &reference,
            &base,
        ],
        "replace staged ref at the same commit",
    )
    .await
    .unwrap();

    assert!(
        inspect_staged_worktree(&fixture.config, target, &stage, operation, &base)
            .await
            .is_err()
    );
    assert!(stage.join(".git").is_file());
    assert_eq!(
        crate::workspace_source::resolve_commit(&repository, &git, &reference)
            .await
            .unwrap(),
        base
    );
}

#[tokio::test]
async fn v4_slot_retained_worktree_lookup_checks_registered_incarnation() {
    let fixture = SlotFixture::new().await;
    let opened = fixture.opened().await.receipt;
    fixture.stop(2).await;
    let matches = |operation: &str| {
        crate::worktree::matches_retained_incarnation(
            &fixture.config.home,
            "project",
            SLOT,
            operation,
        )
    };
    assert!(matches(&opened.rt_op_id).unwrap());
    assert!(!matches(&"e".repeat(64)).unwrap());
    let tree = PathBuf::from(opened.resources.worktree_path);
    std::fs::rename(&tree, tree.with_extension("previous")).unwrap();
    assert!(!matches(&opened.rt_op_id).unwrap());
    std::fs::create_dir(&tree).unwrap();
    assert_eq!(
        matches(&opened.rt_op_id).unwrap_err().code,
        "worktree_incarnation_unconfirmed"
    );
}

#[tokio::test]
async fn v4_slot_stale_purge_cannot_remove_newer_incarnation() {
    let fixture = SlotFixture::new().await;
    let opened = fixture.opened().await.receipt;
    fixture.stop(2).await;
    let restart = ControlRequest::RestartAgent(fixture.request(
        3,
        3,
        RestartAgentPayload {
            rt_op_id: "c".repeat(64),
            agent: ReopenAgent {
                agent_id: opened.resources.agent_id.clone(),
                conversation_id: opened.conversation_id,
                cwd: opened.resources.worktree_path.clone(),
                home: opened.resources.home,
                launch: SlotFixture::launch("1"),
            },
        },
    ));
    fixture
        .post("/runtime/control", &restart)
        .await
        .error_for_status()
        .unwrap();
    let home = fixture.config.agent_home(SLOT);
    let process_file = home.join("process");
    let process = wait_for_pids::<1>(&process_file, Duration::from_secs(5)).await;
    let stale = fixture.request(
        2,
        2,
        PurgeAgentSlotPayload {
            rt_op_id: "b".repeat(64),
            slot: opened.resources.agent_id,
            worktree: Some(WorktreeTarget {
                workspace: "project".into(),
                name: SLOT.into(),
            }),
        },
    );
    let response = fixture.post("/runtime/agents/agent-1/purge", &stale).await;
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    assert_eq!(
        response.json::<MutationRefusal>().await.unwrap(),
        MutationRefusal::StaleFence { current_fence: 3 }
    );
    assert_eq!(
        wait_for_pids(&process_file, Duration::from_secs(5)).await,
        process
    );
    assert!(std::path::Path::new(&opened.resources.worktree_path).is_dir());
    fixture.stop(4).await;
}

#[tokio::test]
async fn v4_slot_definite_spawn_failure_retries_in_the_same_boot() {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = SlotFixture::new().await;
    let program = fixture.config.home.join("bridge-launcher");
    let mut request = fixture.open(1, 'a', "1");
    request.request.launch.program = program.to_str().unwrap().into();
    let response = fixture.post(OPEN_AGENT_COMPLETE_PATH, &request).await;
    assert!(!response.status().is_success());
    assert!(fixture.supervisor.bridge(SLOT).await.is_none());
    std::fs::write(&program, b"#!/bin/sh\nexec /bin/sh \"$@\"\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let opened: OpenAgentCompleteResponse = fixture
        .post(OPEN_AGENT_COMPLETE_PATH, &request)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(opened.receipt.rt_op_id, request.request.rt_op_id);
    assert_eq!(
        std::fs::read(fixture.config.agent_home(SLOT).join("conversation-effects")).unwrap(),
        b"created\n",
    );
    fixture.stop(2).await;
}
