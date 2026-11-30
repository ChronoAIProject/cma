use super::*;
use layer2_core::sandbox::{AutomaticRuntimeUpdatePolicy, SandboxPolicy, SandboxPolicySource};
use layer2_core::{PlatformSettings, StoreError, StoredPlatformSettings};

pub(super) struct EnabledSchedule;

#[async_trait::async_trait]
impl SandboxPolicySource for EnabledSchedule {
    async fn current_sandbox_policy(&self) -> Result<SandboxPolicy, StoreError> {
        Ok(SandboxPolicy::default())
    }

    async fn automatic_runtime_update_policy(
        &self,
    ) -> Result<Option<AutomaticRuntimeUpdatePolicy>, StoreError> {
        let mut settings = PlatformSettings::default();
        settings.runtime_updates.auto_update_enabled = true;
        settings.runtime_updates.enabled_since = Some(NOW.into());
        settings.runtime_updates.enabled_revision = Some(1);
        Ok(AutomaticRuntimeUpdatePolicy::from_settings(
            &StoredPlatformSettings {
                revision: 1,
                settings,
                changes: Default::default(),
            },
        ))
    }
}

#[tokio::test]
async fn runtime_view_reports_daily_eligibility_for_a_current_managed_image() {
    use crate::rest::sandbox_runtime_update::SandboxRuntimeUpdateView;

    let sandbox = native_runtime_update_sandbox(
        stored_sandbox("sbx_current", "owner", SandboxStatus::Active, 4),
        false,
    );
    let image = sandbox
        .retained_runtime_binding()
        .unwrap()
        .runtime_version
        .clone();
    for (policy, enabled) in [
        (
            Arc::new(EnabledSchedule) as Arc<dyn SandboxPolicySource>,
            true,
        ),
        (
            Arc::new(SandboxPolicy::default()) as Arc<dyn SandboxPolicySource>,
            false,
        ),
    ] {
        let service = SandboxRuntimeUpdateService::new(
            Arc::new(InMemorySandboxStore::default()),
            image.clone(),
        )
        .with_automatic_policy(policy);
        let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;
        assert!(!view.update_available);
        assert_eq!(view.automatic_update_eligible, Some(enabled));
        assert_eq!(view.automatic_update_blocked_reason.is_none(), enabled);
    }
}

#[tokio::test]
async fn failed_runtime_cannot_advertise_daily_schedule() {
    use crate::rest::sandbox_runtime_update::SandboxRuntimeUpdateView;

    let mut sandbox = native_runtime_update_sandbox(
        stored_sandbox("sbx_update", "owner", SandboxStatus::Active, 4),
        false,
    );
    sandbox.validate().unwrap();
    let image = sandbox
        .retained_runtime_binding()
        .unwrap()
        .runtime_version
        .clone();
    let service =
        SandboxRuntimeUpdateService::new(Arc::new(InMemorySandboxStore::default()), image.clone())
            .with_automatic_policy(Arc::new(EnabledSchedule));
    assert_eq!(
        SandboxRuntimeUpdateView::new(&sandbox, &service)
            .await
            .automatic_update_eligible,
        Some(true)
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
    assert!(!sandbox
        .clone()
        .check_daily_runtime_update(&image, NOW)
        .unwrap());
    let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;
    assert!(!view.can_update);
    assert_eq!(view.automatic_update_eligible, Some(false));
    assert!(view
        .automatic_update_blocked_reason
        .unwrap()
        .contains("Sandbox failure"));
}

#[tokio::test]
async fn unconfirmed_desktop_runtime_blocks_daily_checks_and_schedule() {
    use crate::rest::sandbox_runtime_update::SandboxRuntimeUpdateView;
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
    assert!(!sandbox.check_daily_runtime_update(&target, NOW).unwrap());
    assert_eq!(sandbox, before);

    let service =
        SandboxRuntimeUpdateService::new(Arc::new(InMemorySandboxStore::default()), target)
            .with_automatic_policy(Arc::new(EnabledSchedule));
    let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;
    assert_eq!(view.current_version_confirmed, Some(false));
    assert_eq!(view.automatic_update_eligible, Some(false));
    assert_eq!(
        view.automatic_update_blocked_reason.as_deref(),
        Some("The current Desktop runtime could not be confirmed.")
    );
}

#[tokio::test]
async fn paused_current_and_queued_managed_runtimes_keep_future_eligibility() {
    use crate::rest::sandbox_runtime_update::{
        SandboxRuntimeUpdateStatus, SandboxRuntimeUpdateView,
    };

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
    let service =
        SandboxRuntimeUpdateService::new(Arc::new(InMemorySandboxStore::default()), current)
            .with_automatic_policy(Arc::new(EnabledSchedule));
    let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;
    assert_eq!(view.automatic_update_eligible, Some(true));
    assert!(!view.can_update);

    let next = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    assert!(sandbox
        .request_runtime_update(next.clone(), false, NOW.into())
        .unwrap());
    let service = SandboxRuntimeUpdateService::new(Arc::new(InMemorySandboxStore::default()), next)
        .with_automatic_policy(Arc::new(EnabledSchedule));
    let view = SandboxRuntimeUpdateView::new(&sandbox, &service).await;
    assert_eq!(view.state, SandboxRuntimeUpdateStatus::Queued);
    assert_eq!(view.automatic_update_eligible, Some(true));
    assert!(view.blocked_reason.unwrap().contains("Waiting"));
}
