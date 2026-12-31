use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::profiles::WorkspaceProfileRef;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use cma_sandbox_domain::workspace_bootstrap::{
    is_create_lease_id, lifecycle_bootstrap_allows, workspace_bootstrap_allows,
    workspace_profile_slot_matches, BootstrapParent, BootstrapRuntime, BootstrapUse,
    BootstrapWorkspace, LifecycleBootstrap,
};
use cma_types::WorkspaceProfileId;

#[test]
fn create_lease_names_exact_sandbox() {
    assert!(is_create_lease_id("create:箱".as_bytes(), "箱".as_bytes()));
    assert!(!is_create_lease_id(b"delete:sbx_1", b"sbx_1"));
    assert!(!is_create_lease_id(b"create:sbx_2", b"sbx_1"));
    assert!(!is_create_lease_id(b"create:sbx_10", b"sbx_1"));
}

#[test]
fn lifecycle_bootstrap_requires_live_create() {
    let lifecycle = |kind, phase, operation| LifecycleBootstrap {
        origin_operation: "launch",
        lease: Some((kind, phase, operation)),
        has_suspension: false,
        retired: false,
        failed: false,
    };
    let permits = |retained| {
        lifecycle_bootstrap_allows(
            SandboxStatus::Provisioning,
            b"sbx_1",
            "launch",
            Some(retained),
        )
    };
    for kind in [
        MajorOpKind::ProvisionSandbox,
        MajorOpKind::ClaimPreparedSandbox,
    ] {
        assert!(permits(lifecycle(
            kind,
            OpExecPhase::Executing,
            b"create:sbx_1"
        )));
    }
    assert!(!permits(lifecycle(
        MajorOpKind::ProvisionSandbox,
        OpExecPhase::FencingRollback,
        b"create:sbx_1"
    )));
    assert!(!permits(lifecycle(
        MajorOpKind::ReviveSandbox,
        OpExecPhase::Executing,
        b"create:sbx_1"
    )));
    assert!(!permits(lifecycle(
        MajorOpKind::ProvisionSandbox,
        OpExecPhase::Executing,
        b"create:sbx_2"
    )));
    let retained = lifecycle(
        MajorOpKind::ProvisionSandbox,
        OpExecPhase::Executing,
        b"create:sbx_1",
    );
    assert!(!permits(LifecycleBootstrap {
        has_suspension: true,
        ..retained
    }));
    assert!(!permits(LifecycleBootstrap {
        origin_operation: "other",
        ..retained
    }));
    assert!(!permits(LifecycleBootstrap {
        retired: true,
        ..retained
    }));
    assert!(!permits(LifecycleBootstrap {
        failed: true,
        ..retained
    }));
}

#[test]
fn profile_slot_requires_id_and_revision() {
    let profiles = [
        WorkspaceProfileRef::new(WorkspaceProfileId("wkp_other".into()), 7),
        WorkspaceProfileRef::new(WorkspaceProfileId("wkp_expected".into()), 8),
    ];
    assert!(workspace_profile_slot_matches(
        &profiles,
        Some(1),
        "wkp_expected",
        8
    ));
    assert!(!workspace_profile_slot_matches(
        &profiles,
        Some(0),
        "wkp_expected",
        7
    ));
    assert!(!workspace_profile_slot_matches(
        &profiles,
        Some(1),
        "wkp_expected",
        7
    ));
    assert!(!workspace_profile_slot_matches(
        &profiles,
        Some(2),
        "wkp_expected",
        8
    ));
    assert!(workspace_profile_slot_matches(
        &profiles,
        None,
        "unrelated",
        0
    ));
}

#[test]
fn ready_replays_inspection_but_cannot_prepare() {
    let profiles = [WorkspaceProfileRef::new(
        WorkspaceProfileId("wkp_expected".into()),
        4,
    )];
    let parent = BootstrapParent {
        sandbox_id: "sbx_1",
        owner: "owner",
        status: SandboxStatus::Provisioning,
        lifecycle: None,
        profiles: &profiles,
        credential_delivered: true,
    };
    let child = BootstrapWorkspace {
        sandbox_id: "sbx_1",
        owner: "owner",
        status: WorkspaceStatus::Ready,
        profile_slot: Some(0),
        profile_id: "wkp_expected",
        profile_revision: 4,
        has_work_lease: false,
        failed: false,
        removed: false,
    };
    let runtime = BootstrapRuntime {
        high_water: 2,
        binding: Some((Some(2), Some("boot"))),
        home: Some((true, false)),
    };
    assert!(workspace_bootstrap_allows(
        parent,
        child,
        runtime,
        BootstrapUse::Inspect
    ));
    assert!(!workspace_bootstrap_allows(
        parent,
        child,
        runtime,
        BootstrapUse::Prepare
    ));
    assert!(!workspace_bootstrap_allows(
        parent,
        BootstrapWorkspace {
            has_work_lease: true,
            ..child
        },
        runtime,
        BootstrapUse::Inspect
    ));
    let preparing = BootstrapWorkspace {
        status: WorkspaceStatus::Preparing,
        ..child
    };
    assert!(workspace_bootstrap_allows(
        parent,
        preparing,
        runtime,
        BootstrapUse::Prepare
    ));
    assert!(!workspace_bootstrap_allows(
        parent,
        preparing,
        BootstrapRuntime {
            home: Some((true, true)),
            ..runtime
        },
        BootstrapUse::Prepare
    ));
    assert!(!workspace_bootstrap_allows(
        parent,
        preparing,
        BootstrapRuntime {
            high_water: 3,
            ..runtime
        },
        BootstrapUse::Prepare
    ));
    assert!(!workspace_bootstrap_allows(
        parent,
        BootstrapWorkspace {
            owner: "foreign",
            ..preparing
        },
        runtime,
        BootstrapUse::Prepare
    ));
}

#[test]
fn workspace_admission_keeps_original_routes() {
    use cma_sandbox_domain::sandbox::workspace_admission::{
        workspace_admission_route, WorkspaceAdmissionKind as Kind, WorkspaceAdmissionRoute as Route,
    };
    use cma_sandbox_domain::sandbox_origin::SandboxOrigin;

    let origin = SandboxOrigin::Lifecycle {
        operation_id: "originating-launch".into(),
    };
    assert_eq!(Kind::Manual.allowed_status(), SandboxStatus::Active);
    assert_eq!(
        Kind::SandboxProfile.allowed_status(),
        SandboxStatus::Provisioning
    );
    for kind in [Kind::Manual, Kind::Trigger, Kind::Lifecycle] {
        assert_eq!(kind.allowed_status(), SandboxStatus::Active);
        assert!(matches!(
            workspace_admission_route(kind, SandboxStatus::Paused, true, &origin, false, None),
            Route::Ordinary
        ));
    }
    assert!(matches!(
        workspace_admission_route(
            Kind::SandboxProfile,
            SandboxStatus::Provisioning,
            true,
            &origin,
            true,
            Some(OpExecPhase::Executing)
        ),
        Route::Profile(false)
    ));
    assert!(matches!(
        workspace_admission_route(
            Kind::SandboxProfile,
            SandboxStatus::Provisioning,
            false,
            &origin,
            false,
            None
        ),
        Route::Lifecycle("originating-launch")
    ));

    let manual = SandboxOrigin::Manual;
    for (status, runtime, phase, permitted) in [
        (
            SandboxStatus::Provisioning,
            true,
            Some(OpExecPhase::Executing),
            true,
        ),
        (
            SandboxStatus::Provisioning,
            true,
            Some(OpExecPhase::FencingRollback),
            false,
        ),
        (SandboxStatus::Provisioning, true, None, false),
        (
            SandboxStatus::Provisioning,
            false,
            Some(OpExecPhase::Executing),
            false,
        ),
        (
            SandboxStatus::Active,
            true,
            Some(OpExecPhase::Executing),
            false,
        ),
    ] {
        assert!(matches!(
            workspace_admission_route(Kind::SandboxProfile, status, false, &manual, runtime, phase),
            Route::Profile(allowed) if allowed == permitted
        ));
    }
}

fn bootstrap_lineage_records(
    profiles: &[WorkspaceProfileRef],
) -> (BootstrapParent<'_>, BootstrapWorkspace<'static>) {
    (
        BootstrapParent {
            sandbox_id: "sbx_1",
            owner: "owner",
            status: SandboxStatus::Provisioning,
            lifecycle: Some(LifecycleBootstrap {
                origin_operation: "launch",
                lease: Some((MajorOpKind::ProvisionSandbox, OpExecPhase::Executing, b"create:sbx_1")),
                has_suspension: false,
                retired: false,
                failed: false,
            }),
            profiles,
            credential_delivered: false,
        },
        BootstrapWorkspace {
            sandbox_id: "sbx_1",
            owner: "owner",
            status: WorkspaceStatus::Preparing,
            profile_slot: Some(0),
            profile_id: "wkp_expected",
            profile_revision: 4,
            has_work_lease: false,
            failed: false,
            removed: false,
        },
    )
}

fn bootstrap_agent_record() -> cma_sandbox_domain::sandbox::agent_bootstrap::BootstrapAgent<'static> {
    use cma_sandbox_domain::sandbox::agent_bootstrap::BootstrapAgent;
    use cma_sandbox_domain::status::AgentStatus;

    BootstrapAgent {
        owner: "owner",
        sandbox_id: "sbx_1",
        workspace_id: "workspace",
        status: AgentStatus::Starting,
        lease: None,
        stop_requested: false,
    }
}

#[test]
fn workspace_lineage_keeps_the_exact_profile() {
    use cma_sandbox_domain::workspace_bootstrap::workspace_bootstrap_lineage;

    let profiles = [WorkspaceProfileRef::new(WorkspaceProfileId("wkp_expected".into()), 4)];
    let (parent, child) = bootstrap_lineage_records(&profiles);
    assert!(workspace_bootstrap_lineage(parent, child));
    for bad_child in [
        BootstrapWorkspace { owner: "other", ..child },
        BootstrapWorkspace { sandbox_id: "other", ..child },
        BootstrapWorkspace { profile_slot: None, ..child },
        BootstrapWorkspace { profile_slot: Some(1), ..child },
        BootstrapWorkspace { profile_id: "other", ..child },
        BootstrapWorkspace { profile_revision: 3, ..child },
        BootstrapWorkspace { status: WorkspaceStatus::Removed, ..child },
        BootstrapWorkspace { failed: true, ..child },
        BootstrapWorkspace { removed: true, ..child },
    ] {
        assert!(!workspace_bootstrap_lineage(parent, bad_child));
    }
}

#[test]
fn workspace_preparation_defers_only_before_runtime_delivery() {
    use cma_sandbox_domain::workspace_bootstrap::workspace_preparation_deferred;

    let profiles = [WorkspaceProfileRef::new(WorkspaceProfileId("wkp_expected".into()), 4)];
    let (parent, child) = bootstrap_lineage_records(&profiles);
    assert!(workspace_preparation_deferred(parent, child, false, false));
    assert!(!workspace_preparation_deferred(parent, child, true, false));
    assert!(workspace_preparation_deferred(parent, child, false, true));
    let parent = BootstrapParent { credential_delivered: true, ..parent };
    assert!(workspace_preparation_deferred(parent, child, false, false));
    assert!(!workspace_preparation_deferred(parent, child, false, true));
    assert!(!workspace_preparation_deferred(
        parent, BootstrapWorkspace { status: WorkspaceStatus::Ready, ..child }, false, false,
    ));
}

#[test]
fn agent_lifecycle_admission_preserves_parent_and_stop_refusals() {
    use cma_sandbox_domain::agent_transition::AgentRuntimeEffects;
    use cma_sandbox_domain::provenance_records::AgentOrigin;
    use cma_sandbox_domain::sandbox::agent_bootstrap::{
        agent_bootstrap_lineage, agent_bootstrap_operation, BootstrapAgent,
    };

    let profiles = [WorkspaceProfileRef::new(WorkspaceProfileId("wkp_expected".into()), 4)];
    let (parent, child) = bootstrap_lineage_records(&profiles);
    let origin = AgentOrigin::Lifecycle { operation_id: "launch".into() };
    let agent = bootstrap_agent_record();
    let effects = AgentRuntimeEffects {
        work_receipts: false,
        cleanup_debt: false,
        resolved_skills: false,
        warm_conversation_id: false,
        live_skills: false,
        conversation_id: false,
        runtime_generation: false,
        active_turn: false,
        operation: false,
        queued_messages: false,
        ready_at: false,
    };
    assert_eq!(agent_bootstrap_operation(&origin, agent, parent, effects), Some("launch"));
    let stopped = BootstrapAgent { stop_requested: true, ..agent };
    assert_eq!(agent_bootstrap_operation(&origin, stopped, parent, effects), None);
    let debt = AgentRuntimeEffects { cleanup_debt: true, ..effects };
    assert_eq!(agent_bootstrap_operation(&origin, agent, parent, debt), None);
    assert_eq!(agent_bootstrap_lineage(&origin, agent, parent, effects, "workspace", child), Some("launch"));
    assert_eq!(agent_bootstrap_lineage(&origin, agent, parent, effects, "other", child), None);
}

#[test]
fn prepared_agent_keeps_exact_active_parent_and_warm_conversation() {
    use cma_sandbox_domain::provenance_records::AgentOrigin;
    use cma_sandbox_domain::sandbox::agent_bootstrap::{
        prepared_agent_bootstrap, BootstrapAgent, PreparedAgentState,
    };

    let profiles = [WorkspaceProfileRef::new(WorkspaceProfileId("wkp_expected".into()), 4)];
    let (parent, child) = bootstrap_lineage_records(&profiles);
    let parent = BootstrapParent { status: SandboxStatus::Active, ..parent };
    let child = BootstrapWorkspace { status: WorkspaceStatus::Ready, ..child };
    let origin = AgentOrigin::Lifecycle { operation_id: "launch".into() };
    let agent = BootstrapAgent {
        lease: Some((MajorOpKind::StartAgent, OpExecPhase::Executing)),
        ..bootstrap_agent_record()
    };
    let prepared = PreparedAgentState {
        ready: false,
        failed: false,
        stopped: false,
        deleted: false,
        active_turn: false,
        operation: false,
        warm_conversation: true,
    };
    assert_eq!(prepared_agent_bootstrap(&origin, agent, parent, prepared, "workspace", child), Some("launch"));
    let cold = PreparedAgentState { warm_conversation: false, ..prepared };
    assert_eq!(prepared_agent_bootstrap(&origin, agent, parent, cold, "workspace", child), None);
    let admitted = AgentOrigin::Lifecycle { operation_id: "other".into() };
    assert_eq!(prepared_agent_bootstrap(&admitted, agent, parent, prepared, "workspace", child), None);
    let pending = BootstrapParent { status: SandboxStatus::Provisioning, ..parent };
    assert_eq!(prepared_agent_bootstrap(&origin, agent, pending, prepared, "workspace", child), None);
}
