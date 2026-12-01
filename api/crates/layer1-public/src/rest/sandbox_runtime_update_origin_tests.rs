use super::*;
use crate::rest::sandbox_runtime_update::SandboxRuntimeUpdateView;
use layer2_core::profiles::EnvironmentVariable;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::SandboxRuntimeImageOrigin::{ManagedMachine, UserSelected};
use layer3_adapter::PinnedReleasedRuntime;

fn shared_desktop_sandbox(
    image: &str,
    origin: Option<layer2_core::sandbox::SandboxRuntimeImageOrigin>,
) -> Sandbox {
    let mut sandbox = native_runtime_update_sandbox(
        stored_sandbox("sbx_update", "owner", SandboxStatus::Active, 4),
        true,
    );
    sandbox.origin = SandboxOrigin::Lifecycle {
        operation_id: "fixture-shared-desktop".into(),
    };
    sandbox.profile.content.runtime_image = Some(image.into());
    sandbox.profile.content.environment_variables = vec![EnvironmentVariable {
        name: "CMA_MACHINE_INCLUDED".into(),
        value: "1".into(),
    }];
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
    sandbox.runtime.as_mut().unwrap().runtime_version = image.into();
    let home = sandbox.lifecycle.home.as_mut().unwrap();
    let native = home.native_pool.as_mut().unwrap();
    native.request.pool.spec.image.uri = image.into();
    if let Some(claim) = native.claim.as_mut() {
        claim.request.pool.spec.image.uri = image.into();
    }
    if let Some(authority) = home
        .receipt
        .as_mut()
        .and_then(|receipt| receipt.native_authority.as_mut())
    {
        authority.claim.request.pool.spec.image.uri = image.into();
    }
    sandbox.lifecycle.runtime_image_origin = origin;
    sandbox.validate().unwrap();
    sandbox
}

#[tokio::test]
async fn managed_machine_view_resolves_machine_lane_and_decouples_update_scope() {
    let agent_latest = format!("registry.example/agent@sha256:{}", "a".repeat(64));
    let machine_v1 = format!("registry.example/omarchy@sha256:{}", "1".repeat(64));
    let machine_v2 = format!("registry.example/omarchy@sha256:{}", "2".repeat(64));
    let releases = Arc::new(PinnedReleasedRuntime::new(
        agent_latest.clone(),
        Some(machine_v2.clone()),
    ));
    let enabled_store = Arc::new(
        InMemorySandboxStore::default().with_managed_machine_runtime_version(machine_v2.clone()),
    );
    let enabled = SandboxRuntimeUpdateService::with_released(enabled_store, releases.clone())
        .with_automatic_policy(Arc::new(SandboxPolicy::default()));

    // Outdated Shared Desktop with ManagedMachine origin -> available update on Machine lane.
    let outdated = shared_desktop_sandbox(&machine_v1, Some(ManagedMachine));
    let view =
        serde_json::to_value(SandboxRuntimeUpdateView::new(&outdated, &enabled).await).unwrap();
    assert_eq!(view["image_origin"], "managed_machine");
    assert_eq!(view["current_version"], machine_v1);
    assert_eq!(view["latest_version"], machine_v2);
    assert_ne!(view["latest_version"], agent_latest);
    assert_eq!(view["preserves_home"], true);
    assert_eq!(view["current_version_confirmed"], true);
    assert_eq!(view["update_available"], true);
    assert_eq!(view["can_update"], true);
    assert!(view.get("automatic_update_eligible").is_none());
    assert_eq!(view["state"], "available");
    assert!(view["blocked_reason"].is_null());

    // Brand-new up-to-date Shared Desktop -> up_to_date with no unavailable notice.
    let up_to_date = shared_desktop_sandbox(&machine_v2, Some(ManagedMachine));
    let view =
        serde_json::to_value(SandboxRuntimeUpdateView::new(&up_to_date, &enabled).await).unwrap();
    assert_eq!(view["image_origin"], "managed_machine");
    assert_eq!(view["current_version"], machine_v2);
    assert_eq!(view["latest_version"], machine_v2);
    assert_eq!(view["preserves_home"], true);
    assert_eq!(view["current_version_confirmed"], true);
    assert_eq!(view["update_available"], false);
    assert_eq!(view["can_update"], false);
    assert!(view.get("automatic_update_eligible").is_none());
    assert_eq!(view["state"], "up_to_date");
    assert!(view["blocked_reason"].is_null());

    // ManagedMachine keeps its provenance and Machine lane even when update rollout is disabled.
    let scoped_off_store = Arc::new(
        InMemorySandboxStore::default()
            .with_managed_machine_runtime_version(machine_v2.clone())
            .with_machine_runtime_update_scope_blocked(true),
    );
    let scoped_off = SandboxRuntimeUpdateService::with_released(scoped_off_store, releases)
        .with_automatic_policy(Arc::new(SandboxPolicy::default()));
    let view =
        serde_json::to_value(SandboxRuntimeUpdateView::new(&outdated, &scoped_off).await).unwrap();
    assert_eq!(view["image_origin"], "managed_machine");
    assert_eq!(view["latest_version"], machine_v2);
    assert_eq!(view["preserves_home"], true);
    assert_eq!(view["can_update"], false);
    assert!(view.get("automatic_update_eligible").is_none());
    assert_eq!(
        view["blocked_reason"],
        "Managed Machine runtime updates are disabled for this Sandbox."
    );

    // Custom image at the exact same digest on Shared Desktop stays excluded.
    let custom = shared_desktop_sandbox(&machine_v1, Some(UserSelected));
    let view =
        serde_json::to_value(SandboxRuntimeUpdateView::new(&custom, &enabled).await).unwrap();
    assert_eq!(view["image_origin"], "user_selected");
    assert_eq!(view["preserves_home"], false);
    assert_eq!(view["update_available"], false);
    assert_eq!(view["can_update"], false);
    assert!(view.get("automatic_update_eligible").is_none());
    assert_eq!(
        view["blocked_reason"],
        "Managed runtime updates require a managed Sandbox image."
    );
}

#[tokio::test]
async fn managed_machine_rest_read_reports_machine_lane_cleanly() {
    let agent_v2 = format!("registry.example/agent@sha256:{}", "a".repeat(64));
    let machine_v1 = format!("registry.example/omarchy@sha256:{}", "1".repeat(64));
    let machine_v2 = format!("registry.example/omarchy@sha256:{}", "2".repeat(64));

    use layer2_core::sandbox::store::{
        SandboxAdmission, SandboxAdmissionName, SandboxAdmissionResult, SandboxAdmissionStore,
    };

    let mut shared_desktop = shared_desktop_sandbox(&machine_v1, Some(ManagedMachine));
    let mut initial = shared_desktop.clone();
    initial.status = SandboxStatus::Provisioning;
    initial.runtime = None;
    initial.lifecycle = Default::default();
    initial.lifecycle.runtime_image_origin = Some(ManagedMachine);
    initial.credential.key_generation = 0;
    initial.credential.delivered = false;
    initial.credential.current = None;
    initial.work = SandboxWorkState::settled(NOW.into());
    let admitted_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    let lease = ActiveOpLease::successor(
        None,
        format!("provision:{}", initial.id),
        MajorOpKind::ProvisionSandbox,
        "fixture-member".into(),
        admitted_ms,
    )
    .unwrap();
    initial.hydrate_operation_lease(Some(lease.clone()));
    initial.revision = 1;
    let name = SandboxAdmissionName::Exact(initial.name.clone());
    let admission = SandboxAdmission::new(initial, name, 4, NOW.into()).unwrap();
    shared_desktop.revision = 2;

    let mut f = fixture(3);
    f.store = Arc::new(
        InMemorySandboxStore::default().with_managed_machine_runtime_version(machine_v2.clone()),
    );
    let SandboxAdmissionResult::Created(provisioning) =
        f.store.admit_sandbox(admission).await.unwrap()
    else {
        panic!("expected fresh Sandbox admission");
    };
    assert_eq!(provisioning.in_flight_operation(), Some(&lease));
    shared_desktop.hydrate_operation_lease(Some(lease));
    f.store.save_sandbox(1, shared_desktop).await.unwrap();
    let releases = Arc::new(PinnedReleasedRuntime::new(
        agent_v2,
        Some(machine_v2.clone()),
    ));
    let service = Arc::new(
        SandboxRuntimeUpdateService::with_released(f.store.clone(), releases)
            .with_automatic_policy(Arc::new(SandboxPolicy::default())),
    );
    f.state = HierarchyState::new(
        SandboxService::new(
            f.store.clone(),
            f.profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(f.store.clone(), f.profiles.clone()),
        HierarchyReadService::new(f.store.clone()),
        Arc::new(MemoryOperationStore::default()),
    )
    .with_runtime_updates(service);
    let router = hierarchy_router(f.state);

    let (status, body) = json_response(
        &router,
        authenticated(Method::GET, "/api/v1/sandboxes/sbx_update", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let view = &body["runtime_update"];
    assert_eq!(view["image_origin"], "managed_machine");
    assert_eq!(view["latest_version"], machine_v2);
    assert_eq!(view["preserves_home"], true);
    assert_eq!(view["can_update"], true);
    assert!(view.get("automatic_update_eligible").is_none());
    assert_eq!(view["state"], "available");
    assert!(view["blocked_reason"].is_null());
}
