//! Production adoption tests on Tokio workers with a requested stack of
//! 2 MiB for
//! `native_prepared_adoption_waits_for_parent_and_tool_marker_requires_exact_receipt`.
//! The selector's own fixtures reconcile the Prepared target, publish it
//! Ready and seed the retained parent on a joined large-stack thread against
//! the setup runtime. The measured workers run only production entries: the
//! ordinary Create admission that claims the Ready target at its
//! `claim_ready` await, the Workspace and Agent admissions the shipped
//! services await, and the hosted access-tool `resolve` and `confirm_open`
//! that the Agent open path calls. Production tracing events inside those
//! branches are the debugger-free markers; every call's entry site is
//! recorded as well.
use layer2_core::sandbox::store::WorkspaceWorkerPolicy as _;
use super::*;
use crate::dependency_test_support::worker_stack::{
    on_workers, record_environment, setup_runtime, Capture, Site, Workers, TWO_MIB,
};
use base64::Engine as _;
use futures_util::future::BoxFuture;
use layer3_adapter::hosted::HostedAccessToolSource;
use std::sync::Arc;

const FIXTURE_STACK: usize = 64 * 1024 * 1024;
const PREPARED: &str = "native prepared admission completed";
const ADMITTED: &str = "Agent admission transaction finished";
const TOOL_REFUSED: &str = "Agent access tool authority transaction did not complete";

/// Runs the witness body on a joined large-stack thread. Fixture futures are
/// polled there with `Runtime::block_on` on the setup runtime; only the
/// production entries are spawned onto the measured workers.
fn on_fixture_thread(body: fn()) {
    std::thread::Builder::new()
        .name("worker-stack-fixture-thread".into())
        .stack_size(FIXTURE_STACK)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

/// One production call as a task of the measured workers; its entry site is
/// kept for `verify`.
fn measured<T: Send + 'static>(
    workers: &Workers,
    sites: &mut Vec<(String, Site)>,
    what: &'static str,
    future: BoxFuture<'static, T>,
) -> T {
    let (value, entry) = on_workers(workers, what, future);
    sites.push(entry);
    value
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
fn prepared_create_admission_claims_the_ready_target_on_two_mib_workers() {
    record_environment("e-prepared-create");
    on_fixture_thread(prepared_create_witness);
}

fn prepared_create_witness() {
    let setup = setup_runtime();
    let (client, name, store) = setup.block_on(database());
    open_ready_fixture::install_admission_routing(&store);
    let plan = plan();
    let (record, request) = setup.block_on(async {
        store
            .reconcile_native_prepared_target(Some(&plan), 1, NOW)
            .await
            .unwrap();
        let record = publish_ready(&store).await;
        let request = admission(&store, &plan, "owner", "prepared-create").await;
        (record, request)
    });
    let store = Arc::new(store);
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let mut sites = Vec::new();

    // The ordinary admission body with the fixture's observation clock; the
    // shipped store passes the wall clock to the same function.
    let admitting = store.clone();
    let admitted = measured(
        &workers,
        &mut sites,
        "e-prepared-create",
        Box::pin(async move {
            admitting
                .commit_sandbox_admission_observing(request, || NOW.to_owned())
                .await
        }),
    );
    let SandboxAdmissionResult::Created(warm) = admitted.unwrap() else {
        panic!("a fresh Prepared hit")
    };
    let id = warm.id.to_string();
    sites.extend(capture.sites(
        "e-prepared-create",
        PREPARED,
        &[("outcome", "hit"), ("sandbox_id", id.as_str())],
    ));
    setup.block_on(async {
        assert!(warm.runtime.is_some());
        assert_eq!(warm.id, record.payload.id);
        let warm_fence = ready_receiver_token(&record).get_i64("fence").unwrap() as u64;
        let lease = warm.operation_lease().expect("prepared Create authority");
        assert_eq!(
            lease.op_kind,
            layer2_core::sandbox::lifecycle::MajorOpKind::ClaimPreparedSandbox
        );
        assert_eq!(lease.op_fence, warm_fence + 1);
        assert_eq!(lease.originating_fence(), lease.op_fence);
        assert_eq!(store.get_sandbox(&warm.id).await.unwrap().unwrap(), warm);
        assert!(store
            .consumed_native_prepared_for_sandbox(&warm.id)
            .await
            .unwrap()
            .is_some());
        let prepared = &record.payload.workspaces[0];
        let workspace = store
            .get_workspace(&prepared.id)
            .await
            .unwrap()
            .expect("the Prepared Workspace was transferred");
        assert_eq!(workspace.sandbox_id, warm.id);
        let agent = store
            .get_agent(&prepared.agents[0].id)
            .await
            .unwrap()
            .expect("the Prepared Agent was transferred");
        assert_eq!(agent.sandbox_id, warm.id);
        eprintln!(
            "worker-stack e-prepared-create hit sandbox={} fence={}",
            warm.id, lease.op_fence
        );
        client.database(&name).drop().await.unwrap();
    });
    workers.verify(sites);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
fn retained_prepared_children_and_tool_marker_on_two_mib_workers() {
    record_environment("e-prepared-adoption");
    on_fixture_thread(retained_adoption_witness);
}

fn retained_adoption_witness() {
    let setup = setup_runtime();
    let (client, name, store) = setup.block_on(database());
    open_ready_fixture::install_admission_routing(&store);
    let plan = plan();
    // A parent admitted before atomic child transfer is retained history; the
    // selector's own fixture writes it under the production Create guard.
    let (record, operation_id, parent) = setup.block_on(async {
        store
            .reconcile_native_prepared_target(Some(&plan), 1, NOW)
            .await
            .unwrap();
        let record = publish_ready(&store).await;
        let request = admission(&store, &plan, "owner", "adoption").await;
        let SandboxOrigin::Lifecycle { operation_id } = request.sandbox.origin.clone() else {
            unreachable!()
        };
        let parent = super::adoption_tests::admit_retained_prepared_parent(&store, request).await;
        (record, operation_id, parent)
    });
    let store = Arc::new(store);
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let mut sites = Vec::new();

    let (_, profile) = actual_profiles(&plan);
    let mut candidate = crate::store::agent_access_fixtures::workspace(&parent, "prepared");
    candidate.profile = profile;
    candidate.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    candidate.name = "workspace".into();
    candidate.path = "/home/cma/workspace".into();
    candidate.status = WorkspaceStatus::Preparing;
    candidate.resolved_commit = None;
    candidate.ready_at = None;
    candidate.work = WorkspaceWorkState::new(NOW.into());
    let workspace_admission = WorkspaceAdmission {
        binding: None,
        workspace: candidate,
        kind: WorkspaceAdmissionKind::SandboxProfile,
        event_at: NOW.into(),
    };
    let admitting = store.clone();
    let created = measured(
        &workers,
        &mut sites,
        "e-workspace-admission",
        Box::pin(async move { admitting.admit_workspace(workspace_admission).await }),
    );
    let WorkspaceAdmissionResult::Created(mut workspace) = created.unwrap() else {
        panic!("fresh workspace")
    };
    assert_eq!(workspace.id, record.payload.workspaces[0].id);

    let mut input = crate::store::agent_access_fixtures::admission(&workspace, "prepared");
    input.profile.content = plan.warm.workspaces[0].agents[0].content.clone();
    input.profile.digest = content_digest(&input.profile.content).unwrap();
    input.origin = AgentOrigin::Lifecycle { operation_id };
    input.creation_key = format!("lifecycle:{}", content_digest(&input.origin).unwrap());
    let admitting = store.clone();
    let early = input.clone();
    let refused = measured(
        &workers,
        &mut sites,
        "e-agent-admission-refused",
        Box::pin(async move { admitting.admit_agent(early).await.map(|_| ()) }),
    );
    assert!(
        matches!(refused, Err(SandboxStoreError::SandboxNotReady)),
        "{refused:?}"
    );

    // The parent's credential arrives, then its Workspace and runtime become
    // ready, as the selector advances them.
    let parent = setup.block_on(async {
        assert_eq!(parent.status, SandboxStatus::Provisioning);
        let mut parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let previous = parent.revision;
        parent.credential = crate::store::agent_access_fixtures::sandbox("prepared").credential;
        parent.revision += 1;
        store.save_sandbox(previous, parent.clone()).await.unwrap();
        assert!(workspace.profile_bootstrap_is_ready(&parent));
        workspace.status = WorkspaceStatus::Ready;
        workspace.resolved_commit = record.payload.workspaces[0].resolved_commit.clone();
        workspace.ready_at = Some(NOW.into());
        workspace.revision += 1;
        store
            .save_workspace(workspace.revision - 1, workspace.clone())
            .await
            .unwrap();
        let mut parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let previous = parent.revision;
        parent.status = SandboxStatus::Active;
        parent.work.settle(NOW.into());
        parent.revision += 1;
        store.save_sandbox(previous, parent.clone()).await.unwrap();
        parent
    });

    let admitting = store.clone();
    let first = input.clone();
    let admitted = measured(
        &workers,
        &mut sites,
        "e-agent-admission",
        Box::pin(async move { admitting.admit_agent(first).await }),
    );
    let agent = admitted.unwrap().creation().agent.clone();
    assert_eq!(agent.id, record.payload.workspaces[0].agents[0].id);
    assert_eq!(
        agent.work.warm_conversation_id.as_deref(),
        Some("prepared-session")
    );
    let admitting = store.clone();
    let replayed = measured(
        &workers,
        &mut sites,
        "e-agent-admission-replay",
        Box::pin(async move { admitting.admit_agent(input).await }),
    );
    assert_eq!(replayed.unwrap().creation().agent.id, agent.id);
    sites.extend(capture.sites(
        "e-agent-admission-refused",
        ADMITTED,
        &[("outcome", "unconfirmed")],
    ));
    sites.extend(capture.sites("e-agent-admission", ADMITTED, &[("outcome", "created")]));

    // The original StartAgent admission, then the startup custody of the
    // worker that opens it, as the selector seeds it.
    let (agent, snapshot) = setup.block_on(async {
        let admitted = store.get_agent(&agent.id).await.unwrap().unwrap();
        let lease = admitted.operation_lease().unwrap();
        assert_eq!(
            lease.op_kind,
            layer2_core::sandbox::lifecycle::MajorOpKind::StartAgent
        );
        assert_eq!(lease.op_fence, 1);
        let agent =
            open_ready_fixture::seed_startup_custody(&store, &agent, "prepared-worker", 2).await;
        let snapshot = store.agent_provenance_snapshot(&agent.id).await.unwrap();
        (agent, snapshot)
    });
    let open = layer3_adapter::AgentOpenRequest::new(
        format!("agent:{}:open:v1", agent.id),
        crate::sandbox::runtime_options(
            &agent,
            &parent,
            snapshot.resource.lineage.worktree.as_ref().unwrap(),
        ),
        None,
    );
    let runtime =
        layer3_adapter::RuntimeHandle(parent.runtime.as_ref().unwrap().runtime_id.clone());
    let encryption = crate::store::AuthEncryptionKey::from_base64(
        &base64::engine::general_purpose::STANDARD.encode([9; 32]),
    )
    .unwrap();
    let source = crate::store::agent_access_tools::MongoAgentAccessToolSource::new(
        store.clone(),
        "https://control.example.test",
        &encryption,
    )
    .unwrap();

    let (tools, at, request) = (source.clone(), runtime.clone(), open.clone());
    let binding = measured(
        &workers,
        &mut sites,
        "e-tool-resolve",
        Box::pin(async move { tools.resolve(&at, &request, 2).await }),
    )
    .unwrap()
    .expect("the Prepared Agent resolves its access tool");
    let (tools, held) = (source.clone(), binding.clone());
    let wrong = measured(
        &workers,
        &mut sites,
        "e-tool-confirm-foreign",
        Box::pin(async move { tools.confirm_open(&held, "wrong-conversation").await }),
    );
    assert!(wrong.is_err());
    sites.extend(capture.sites(
        "e-tool-confirm-foreign",
        TOOL_REFUSED,
        &[
            ("operation", "confirm_open"),
            ("agent_id", agent.id.as_str()),
        ],
    ));
    for what in ["e-tool-confirm", "e-tool-confirm-replay"] {
        let (tools, held) = (source.clone(), binding.clone());
        measured(
            &workers,
            &mut sites,
            what,
            Box::pin(async move { tools.confirm_open(&held, "prepared-session").await }),
        )
        .unwrap();
    }
    // Independent recovery recomputes the ordinary retained receipt after a
    // successful handoff.
    let (tools, at, request) = (source.clone(), runtime, open.clone());
    let reopened = measured(
        &workers,
        &mut sites,
        "e-tool-reopen",
        Box::pin(async move { tools.resolve(&at, &request, 2).await }),
    )
    .unwrap()
    .expect("the retained receipt resolves again");
    assert_ne!(binding, reopened);
    let (tools, held) = (source, reopened);
    measured(
        &workers,
        &mut sites,
        "e-tool-reopen-confirm",
        Box::pin(async move { tools.confirm_open(&held, "prepared-session").await }),
    )
    .unwrap();

    // The exact Prepared receipt binds the original conversation and boot.
    setup.block_on(async {
        let mut changed = snapshot.clone();
        changed
            .resource
            .lineage
            .agent
            .as_mut()
            .unwrap()
            .work
            .warm_conversation_id = Some("foreign".into());
        let mut session = client.start_session().await.unwrap();
        assert!(
            super::prepared_conversation(&store, &changed, &open, &mut session)
                .await
                .is_err()
        );
        changed = snapshot.clone();
        changed
            .resource
            .lineage
            .sandbox
            .runtime
            .as_mut()
            .unwrap()
            .boot_id = Some("c".repeat(32));
        assert!(
            super::prepared_conversation(&store, &changed, &open, &mut session)
                .await
                .unwrap()
                .is_none()
        );
        eprintln!(
            "worker-stack e-prepared-adoption confirmed agent={} workspace={}",
            agent.id, workspace.id
        );
        client.database(&name).drop().await.unwrap();
    });
    workers.verify(sites);
}
