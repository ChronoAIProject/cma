use super::*;
use crate::rest::sandbox_runtime_update::{SandboxRuntimeUpdateStatus, SandboxRuntimeUpdateView};

#[tokio::test]
async fn current_managed_runtime_has_no_update_or_schedule() {
    let sandbox = native_runtime_update_sandbox(
        stored_sandbox("sbx_current", "owner", SandboxStatus::Active, 4),
        false,
    );
    let image = sandbox
        .retained_runtime_binding()
        .unwrap()
        .runtime_version
        .clone();
    let service =
        SandboxRuntimeUpdateService::new(Arc::new(InMemorySandboxStore::default()), image);
    let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;

    assert_eq!(view.state, SandboxRuntimeUpdateStatus::UpToDate);
    assert!(!view.update_available);
    assert!(!view.can_update);
    let wire = serde_json::to_value(view).unwrap();
    for obsolete in [
        "schedule",
        "automatic_update_eligible",
        "automatic_update_blocked_reason",
    ] {
        assert!(
            wire.get(obsolete).is_none(),
            "obsolete update field {obsolete}"
        );
    }
}

#[tokio::test]
async fn failed_runtime_cannot_admit_a_manual_update() {
    let mut sandbox = native_runtime_update_sandbox(
        stored_sandbox("sbx_update", "owner", SandboxStatus::Active, 4),
        false,
    );
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let service =
        SandboxRuntimeUpdateService::new(Arc::new(InMemorySandboxStore::default()), target);
    assert!(
        SandboxRuntimeUpdateView::new(&sandbox, &service)
            .await
            .can_update
    );

    sandbox
        .transition(
            SandboxStatus::Failed,
            NOW.into(),
            Some(TypedFailure {
                class: "terminal_validation".into(),
                detail: "Synthetic retained Sandbox failure".into(),
            }),
        )
        .unwrap();
    sandbox.validate().unwrap();
    assert!(sandbox.supports_retained_runtime_update());
    let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;
    assert!(!view.can_update);
    assert!(view.blocked_reason.unwrap().contains("Sandbox failure"));
}

#[tokio::test]
async fn unconfirmed_desktop_runtime_blocks_manual_update() {
    use layer2_core::sandbox::SandboxRuntimeImageOrigin;

    let mut sandbox = native_runtime_update_sandbox(
        stored_sandbox("sbx_desktop", "owner", SandboxStatus::Active, 4),
        true,
    );
    sandbox.origin = SandboxOrigin::Lifecycle {
        operation_id: "fixture-operation".into(),
    };
    sandbox.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedDesktop);
    sandbox.runtime.as_mut().unwrap().boot_id = None;
    sandbox.validate().unwrap();
    assert!(sandbox.supports_retained_runtime_update());
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let before = sandbox.clone();

    let service =
        SandboxRuntimeUpdateService::new(Arc::new(InMemorySandboxStore::default()), target);
    let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;
    assert_eq!(view.current_version_confirmed, Some(false));
    assert!(!view.can_update);
    assert_eq!(
        view.blocked_reason.as_deref(),
        Some("The current Desktop runtime could not be confirmed.")
    );
    assert_eq!(sandbox, before);
}

#[tokio::test]
async fn paused_runtime_advertises_only_an_exact_manual_target() {
    let mut sandbox = native_runtime_update_sandbox(
        stored_sandbox("sbx_paused", "owner", SandboxStatus::Active, 4),
        false,
    );
    sandbox.begin_pause(NOW.into(), None).unwrap();
    for pause_step in [
        Sandbox::complete_lifecycle_persistent_pause,
        Sandbox::complete_lifecycle_agent_pause,
        Sandbox::complete_lifecycle_runtime_suspension,
        Sandbox::publish_lifecycle_paused,
    ] {
        let fence = sandbox
            .work
            .claim("fixture-worker".into(), NOW, "2026-09-05T01:00:00Z".into())
            .unwrap();
        pause_step(&mut sandbox, "fixture-worker", fence, NOW.into()).unwrap();
    }
    assert_eq!(sandbox.status, SandboxStatus::Paused);
    sandbox.validate().unwrap();
    let current = sandbox
        .retained_runtime_binding()
        .unwrap()
        .runtime_version
        .clone();
    let service = SandboxRuntimeUpdateService::new(
        Arc::new(InMemorySandboxStore::default()),
        current.clone(),
    );
    let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;
    assert_eq!(view.state, SandboxRuntimeUpdateStatus::UpToDate);
    assert!(!view.can_update);

    let next = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let service =
        SandboxRuntimeUpdateService::new(Arc::new(InMemorySandboxStore::default()), next.clone());
    let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;
    assert_eq!(view.state, SandboxRuntimeUpdateStatus::Available);
    assert_eq!(view.current_version.as_deref(), Some(current.as_str()));
    assert_eq!(view.latest_version, next);
    assert!(view.can_update);
    assert!(view.preserves_home);
}
