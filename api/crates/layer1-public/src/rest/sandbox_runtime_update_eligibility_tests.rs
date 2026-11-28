use super::*;

#[tokio::test]
async fn runtime_view_reports_daily_eligibility_for_a_current_managed_image() {
    use crate::rest::sandbox_runtime_update::SandboxRuntimeUpdateView;
    use layer2_core::sandbox::{SandboxPolicy, SandboxPolicySource};

    struct DisabledSchedule;

    #[async_trait::async_trait]
    impl SandboxPolicySource for DisabledSchedule {
        async fn current_sandbox_policy(&self) -> Result<SandboxPolicy, layer2_core::StoreError> {
            Ok(SandboxPolicy::default())
        }

        async fn automatic_pause_allowed(&self, _: &str) -> Result<bool, layer2_core::StoreError> {
            Ok(false)
        }
    }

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
            Arc::new(SandboxPolicy::default()) as Arc<dyn SandboxPolicySource>,
            true,
        ),
        (
            Arc::new(DisabledSchedule) as Arc<dyn SandboxPolicySource>,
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
