use super::*;

#[async_trait::async_trait]
pub trait SandboxRenewalWake: Send + Sync {
    async fn wake_sandbox_renewals(&self, owner: &SubjectId) -> Result<(), StoreError>;
}

impl AuthState {
    // formal: no decision — Install the supplied callback during exclusive initialization.
    pub fn with_sandbox_renewal_wake(
        mut self: Arc<Self>,
        wake: Arc<dyn SandboxRenewalWake>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure before sharing")
            .sandbox_renewal_wake = Some(wake);
        self
    }

    // formal: core — Call the configured wake with its timeout and report an incomplete attempt. | renewal_wake_report_rule
    pub(super) async fn notify_sandbox_renewals(&self, owner: &SubjectId) {
        if let Some(wake) = &self.sandbox_renewal_wake {
            let result =
                tokio::time::timeout(Duration::from_secs(2), wake.wake_sandbox_renewals(owner))
                    .await;
            if super::owner_renewal_rules::renewal_wake_needs_log(result) {
                tracing::warn!("Sandbox credential renewal wake deferred");
            }
        }
    }
}
