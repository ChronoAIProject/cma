use super::*;

#[cfg(target_os = "linux")]
#[tokio::test]
async fn v4_slot_purge_reclaims_home_checkout_and_git_registration() {
    use crate::supervisor::agent::receipts::SlotBinding;
    use cma_runtime_wire::wire::v4::{PurgeAgentSlotPayload, PurgeAgentSlotResponse};
    use std::{fs, os::unix::fs::MetadataExt};
    let fixture = Supervisor::slot_fixture().await;
    let opened = fixture.opened().await.receipt;
    let config = &fixture.supervisor.config;
    let slot = opened.resources.agent_id;
    let binding = SlotBinding::read(config, &slot).unwrap().unwrap();
    let paths = [
        config.agent_home(slot.as_str()),
        opened.resources.worktree_path.into(),
        binding.registration.unwrap().0,
    ];
    let originals = paths.each_ref().map(|path| fs::File::open(path).unwrap());
    let purge = fixture.request(
        2,
        2,
        PurgeAgentSlotPayload {
            rt_op_id: "b".repeat(64),
            slot,
            worktree: Some(binding.worktree),
        },
    );
    let response = fixture.post("/runtime/agents/agent-1/purge", &purge).await;
    let receipt: PurgeAgentSlotResponse =
        response.error_for_status().unwrap().json().await.unwrap();
    assert_eq!(receipt.receipt.rt_op_id, purge.request.rt_op_id);
    assert_eq!(receipt.authority_fence, 2);
    assert!(paths.iter().all(|path| !path.exists()));
    assert!(!paths[0].parent().unwrap().exists());
    fs::create_dir_all(&paths[0]).unwrap();
    fs::write(paths[0].join("keep"), b"successor").unwrap();
    crate::workspace_source::trash::sweep_once(config.home.clone(), 128)
        .await
        .unwrap();
    assert!(originals.map(|file| file.metadata().unwrap().nlink()) == [0; 3]);
    assert_eq!(fs::read(paths[0].join("keep")).unwrap(), b"successor");
}

#[tokio::test]
async fn lower_runtime_generation_cannot_mutate_after_home_authority_advances() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    bootstrap_home(&supervisor, Vec::new()).await;

    let mut successor = fixture.config.clone();
    successor.generation += 1;
    crate::persistent_home::initialize(&successor).unwrap();
    crate::persistent_home::verify(&successor).unwrap();

    for refused in [
        initialize(&supervisor, 2).await,
        rotate(&supervisor, 2).await,
    ] {
        assert_ne!(refused.0, axum::http::StatusCode::OK);
        assert_eq!(refused.1["code"], "persistent_home_invalid");
    }
    assert!(!fixture.config.home.join("project").exists());
    assert!(Supervisor::new(fixture.config.clone(), SupervisorBoundary::default()).is_err());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn post_start_ledger_corruption_fences_v4_mutations() {
    use cma_runtime_wire::wire::v4::*;
    use cma_runtime_wire::wire::FencedRequest;

    let fixture = Supervisor::slot_fixture().await;
    let config = &fixture.supervisor.config;
    let barrier = config
        .state_root
        .join("runtime-mutations")
        .join(crate::ledger_format::BARRIER);
    assert!(barrier.is_file());
    std::fs::write(&barrier, b"{broken").unwrap();

    let workspace = WorkspacePlan {
        workspace_id: "workspace-blocked".into(),
        name: "must-not-prepare".into(),
        source: cma_runtime_wire::workspace::WorkspaceSource::Init,
        clone_depth: 1,
        repository_connection_id: None,
    };
    let install = CommandPlan {
        commands: vec!["touch must-not-install".into()],
        timeout_seconds: 5,
        total_timeout_seconds: 5,
        output_limit_bytes: 4096,
    };
    let mut provenance = fixture.provenance(1);
    provenance.workspace_id = None;
    let bootstrap = FencedRequest::new_v4(
        1,
        BootstrapRuntimePayload {
            rt_op_id: "a".repeat(64),
            credential: CredentialPlan {
                value: cma_runtime_wire::runtime::RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            install: install.clone(),
            default_workspace: workspace.clone(),
        },
        provenance.clone(),
    );
    let initialize = FencedRequest::new_v4(
        1,
        InitializeWorkspacePayload {
            rt_op_id: "b".repeat(64),
            workspace,
            setup: CommandPlan {
                commands: vec![],
                ..install
            },
        },
        provenance,
    );
    let open = fixture.open(1, 'c', "1");
    for response in [
        fixture.post(BOOTSTRAP_RUNTIME_PATH, &bootstrap).await,
        fixture.post(INITIALIZE_WORKSPACE_PATH, &initialize).await,
        fixture.post(OPEN_AGENT_COMPLETE_PATH, &open).await,
    ] {
        assert!(!response.status().is_success());
        let failure: serde_json::Value = response.json().await.unwrap();
        assert_eq!(failure["code"], "mutation_ledger_format_hold");
    }
    assert_eq!(std::fs::read(barrier).unwrap(), b"{broken");
    assert!(!config.home.join("must-not-install").exists());
    assert!(!config.home.join("must-not-prepare").exists());
    assert!(!config
        .agent_home(open.request.resources.agent_id.as_str())
        .exists());
    assert!(!config.home.join("project/.worktrees/agent-1").exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn open_retries_from_claimed_partial_resources_and_preserves_namesakes() {
    use crate::supervisor::agent::receipts::{
        slot_registration, worktree_stage, DirectoryIdentity, HomeAdoption, SlotBinding,
    };
    use cma_runtime_wire::wire::v4::{
        OpenAgentCompleteResponse, PreparedAgentResources, OPEN_AGENT_COMPLETE_PATH,
    };
    let fixture = Supervisor::slot_fixture().await;
    let config = &fixture.supervisor.config;
    let request = fixture.open(1, 'a', "1");
    let operation = &request.request.rt_op_id;
    let plan = &request.request.resources;
    let worktree = &plan.worktree;
    let stage = worktree_stage(&config.home, operation).unwrap();
    std::fs::create_dir_all(&stage).unwrap();
    let git_stage = crate::worktree::stage_resource(
        &config.home,
        config.allow_local_git,
        worktree,
        &plan.base,
        operation,
        stage.clone(),
    )
    .await
    .unwrap();
    let registration = slot_registration(&config.home, worktree, &stage, operation)
        .unwrap()
        .unwrap();
    std::fs::remove_file(stage.join(".git")).unwrap();
    let other_registration = registration.with_extension("unrelated");
    std::fs::create_dir(&other_registration).unwrap();
    std::fs::write(
        other_registration.join("gitdir"),
        stage.join(".git").as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    std::fs::write(other_registration.join("locked"), b"another-operation").unwrap();
    let namesake = stage.with_extension("1");
    std::fs::create_dir(&namesake).unwrap();
    std::fs::write(namesake.join("unrelated"), b"preserved").unwrap();
    let home_plan = crate::supervisor::agent_resources::slot_home_plan(operation, plan.clone());
    let home_stage = crate::agent_home::staging_path(config, plan.agent_id.as_str(), operation);
    std::fs::create_dir_all(&home_stage).unwrap();
    std::fs::write(home_stage.join("partial-home"), b"interrupted").unwrap();
    let home_namesake =
        crate::agent_home::adoption_stage_path(config, plan.agent_id.as_str(), operation, 1);
    std::fs::create_dir(&home_namesake).unwrap();
    std::fs::write(home_namesake.join("unrelated"), b"preserved").unwrap();
    let resolved = PreparedAgentResources {
        agent_id: plan.agent_id.clone(),
        worktree_path: crate::worktree::expected_path(
            &config.home,
            &worktree.workspace,
            &worktree.name,
        )
        .to_str()
        .unwrap()
        .into(),
        branch: crate::worktree::slot_branch(&worktree.name, operation),
        base_commit: git_stage.base_commit,
        home: config
            .agent_home(plan.agent_id.as_str())
            .to_str()
            .unwrap()
            .into(),
    };
    SlotBinding {
        slot: plan.agent_id.clone(),
        workspace: fixture.provenance(1).workspace_id.unwrap(),
        worktree: worktree.clone(),
        operation: operation.clone(),
        resources: Some(resolved.clone()),
        home_identity: None,
        home_plan_digest: None,
        home_adoption: Some(HomeAdoption {
            operation: operation.clone(),
            replacement: DirectoryIdentity::inspect(&config.home, &home_stage)
                .unwrap()
                .unwrap(),
            plan_digest: home_plan.request_sha256,
            populated: false,
            stage_attempt: 0,
        }),
        worktree_identity: DirectoryIdentity::inspect(&config.home, &stage).unwrap(),
        worktree_stage_attempt: 0,
        worktree_conflict_cleanup: false,
        checkout_refusal: None,
        registration: None,
        conversation: None,
        writer: None,
    }
    .write(config)
    .unwrap();
    let failed = fixture.post(OPEN_AGENT_COMPLETE_PATH, &request).await;
    assert!(!failed.status().is_success());
    assert_eq!(
        failed.json::<serde_json::Value>().await.unwrap()["code"],
        "agent_worktree_stage_isolated"
    );
    assert!(!stage.exists());
    assert!(!registration.exists());
    assert_eq!(
        std::fs::read(other_registration.join("locked")).unwrap(),
        b"another-operation"
    );
    assert!(!std::path::Path::new(&resolved.worktree_path).exists());

    let opened = fixture
        .post(OPEN_AGENT_COMPLETE_PATH, &request)
        .await
        .error_for_status()
        .unwrap()
        .json::<OpenAgentCompleteResponse>()
        .await
        .unwrap();
    assert_eq!(opened.receipt.resources, resolved);
    assert_eq!(opened.receipt.rt_op_id, *operation);
    assert_eq!(
        std::fs::read(namesake.join("unrelated")).unwrap(),
        b"preserved"
    );
    assert!(!std::path::Path::new(&resolved.home)
        .join("partial-home")
        .exists());
    assert_eq!(
        std::fs::read(home_namesake.join("unrelated")).unwrap(),
        b"preserved"
    );
    fixture.stop(2).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn v4_slot_open_refuses_changed_pinned_git_registration_before_launch() {
    use crate::supervisor::agent::receipts::{
        slot_registration, worktree_stage, DirectoryIdentity, SlotBinding,
    };
    use crate::supervisor::agent_validation::inspect_staged_worktree;
    use cma_runtime_wire::wire::v4::{PreparedAgentResources, OPEN_AGENT_COMPLETE_PATH};
    let fixture = Supervisor::slot_fixture().await;
    let config = &fixture.supervisor.config;
    let request = fixture.open(1, 'a', "1");
    let operation = &request.request.rt_op_id;
    let plan = &request.request.resources;
    let stage = worktree_stage(&config.home, operation).unwrap();
    let tree = crate::worktree::stage_resource(
        &config.home,
        config.allow_local_git,
        &plan.worktree,
        &plan.base,
        operation,
        stage.clone(),
    )
    .await
    .unwrap();
    inspect_staged_worktree(config, &plan.worktree, &stage, operation, &tree.base_commit)
        .await
        .unwrap()
        .unwrap();
    let registration = slot_registration(&config.home, &plan.worktree, &stage, operation)
        .unwrap()
        .unwrap();
    let home = config.agent_home(plan.agent_id.as_str());
    let published =
        crate::worktree::expected_path(&config.home, &plan.worktree.workspace, &plan.worktree.name);
    let branch_log = config
        .home
        .join(&plan.worktree.workspace)
        .join(".git/logs/refs/heads")
        .join(&tree.branch);
    let prior_log = std::fs::read_to_string(&branch_log).unwrap();
    SlotBinding {
        slot: plan.agent_id.clone(),
        workspace: fixture.provenance(1).workspace_id.unwrap(),
        worktree: plan.worktree.clone(),
        operation: operation.clone(),
        resources: Some(PreparedAgentResources {
            agent_id: plan.agent_id.clone(),
            worktree_path: published.to_str().unwrap().into(),
            branch: tree.branch,
            base_commit: tree.base_commit,
            home: home.to_str().unwrap().into(),
        }),
        home_identity: None,
        home_plan_digest: None,
        home_adoption: None,
        worktree_identity: DirectoryIdentity::inspect(&config.home, &stage).unwrap(),
        worktree_stage_attempt: 0,
        worktree_conflict_cleanup: false,
        checkout_refusal: None,
        registration: Some((
            registration.clone(),
            DirectoryIdentity::inspect(&config.home, &registration)
                .unwrap()
                .unwrap(),
        )),
        conversation: None,
        writer: None,
    }
    .write(config)
    .unwrap();
    std::fs::write(&branch_log, prior_log.replace("CMA slot", "foreign")).unwrap();
    let refused = fixture.post(OPEN_AGENT_COMPLETE_PATH, &request).await;
    assert!(!refused.status().is_success());
    assert_eq!(
        refused.json::<serde_json::Value>().await.unwrap()["code"],
        "agent_slot_identity_changed"
    );
    assert!(stage.is_dir());
    assert!(registration.is_dir());
    assert!(!published.exists());
    assert!(!home.exists());
    assert!(fixture
        .supervisor
        .bridge(plan.agent_id.as_str())
        .await
        .is_none());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn v4_slot_rejects_noncanonical_nested_resources_and_preserves_live_writer() {
    use crate::supervisor::agent::receipts::SlotBinding;
    use cma_runtime_wire::agent::AgentSlot;
    use cma_runtime_wire::wire::v4::{ControlRequest, StopAgentPayload, OPEN_AGENT_COMPLETE_PATH};

    let fixture = Supervisor::slot_fixture().await;
    fixture.opened().await;
    let config = &fixture.supervisor.config;
    let slot = AgentSlot::new("agent-1");
    let binding = SlotBinding::read(config, &slot).unwrap().unwrap();
    let process = fixture.supervisor.bridge(slot.as_str()).await.unwrap();
    let mut other = fixture.open(2, 'f', "1");
    other.request.resources.agent_id = AgentSlot::new("agent-other");
    other.request.resources.worktree.name = "agent-other".into();
    fixture
        .post(OPEN_AGENT_COMPLETE_PATH, &other)
        .await
        .error_for_status()
        .unwrap();
    let sibling = fixture.supervisor.bridge("agent-other").await.unwrap();
    let valid = binding.resources.clone().unwrap();
    for (index, changed) in [
        cma_runtime_wire::wire::v4::PreparedAgentResources {
            agent_id: AgentSlot::new("agent-other"),
            ..valid.clone()
        },
        cma_runtime_wire::wire::v4::PreparedAgentResources {
            home: valid.home.to_owned() + "-foreign",
            ..valid.clone()
        },
        cma_runtime_wire::wire::v4::PreparedAgentResources {
            worktree_path: valid.worktree_path.to_owned() + "-foreign",
            ..valid.clone()
        },
    ]
    .into_iter()
    .enumerate()
    {
        let mut corrupt = binding.clone();
        corrupt.resources = Some(changed);
        corrupt.write(config).unwrap();
        let fence = 3 + index as u64;
        let stop = ControlRequest::StopAgent(fixture.request(
            fence,
            fence,
            StopAgentPayload {
                rt_op_id: format!("{fence:064x}"),
                slot: slot.clone(),
            },
        ));
        let response = fixture.post("/runtime/control", &stop).await;
        assert!(!response.status().is_success());
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap()["code"],
            "agent_slot_identity_changed"
        );
        assert!(!process.is_ended());
        assert!(!sibling.is_ended());
    }
    binding.write(config).unwrap();
    fixture.stop(6).await;
    let stop_sibling = ControlRequest::StopAgent(fixture.request(
        7,
        7,
        StopAgentPayload {
            rt_op_id: "c".repeat(64),
            slot: AgentSlot::new("agent-other"),
        },
    ));
    fixture
        .post("/runtime/control", &stop_sibling)
        .await
        .error_for_status()
        .unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn v4_slot_cleanup_refuses_changed_binding_even_with_equal_operation() {
    use crate::mutation_ledger::{Descendants, Mutation, MutationLifetime, MutationScope};
    use crate::supervisor::agent::receipts::{SlotBinding, SlotWriter};

    let fixture = Supervisor::slot_fixture().await;
    let opened = fixture.opened().await.receipt;
    fixture.stop(2).await;
    let supervisor = &fixture.supervisor;
    let config = &supervisor.config;
    let slot = &opened.resources.agent_id;
    let original = SlotBinding::read(config, slot).unwrap().unwrap();
    let ledger = supervisor.mutations.mutation_ledger().unwrap();
    let operation = "d".repeat(64);
    let permit = ledger
        .admit_mutation(
            3,
            Mutation {
                scope: MutationScope::AgentSlot {
                    workspace: original.workspace.clone(),
                    slot: slot.as_str().into(),
                },
                action: "purge_agent_slot",
                rt_op_id: operation.clone(),
                originating_fence: 3,
                fingerprint: [0; 32],
                descendants: Descendants::Preserve,
                lifetime: MutationLifetime::Home,
                historical_workspace: None,
                historical_worktree: None,
            },
        )
        .await
        .unwrap()
        .unwrap();
    ledger.begin_mutation(&permit).await.unwrap().unwrap();
    for writer in [
        None,
        Some(SlotWriter {
            boot: supervisor.boot_id().into(),
            operation: original.operation.clone(),
        }),
    ] {
        let mut changed = original.clone();
        changed.home_plan_digest = Some("a".repeat(64));
        changed.writer = writer;
        changed.write(config).unwrap();
        assert_eq!(
            supervisor
                .trash_slot_artifacts(&permit, &operation, original.clone())
                .await
                .unwrap_err()
                .code,
            "agent_slot_identity_changed"
        );
        assert!(std::path::Path::new(&opened.resources.worktree_path).is_dir());
        assert_eq!(
            std::fs::read(config.agent_home(slot.as_str()).join("profile")).unwrap(),
            b"retained"
        );
        assert!(SlotBinding::read(config, slot)
            .unwrap()
            .unwrap()
            .same_writer_lineage(&changed));
    }
}
