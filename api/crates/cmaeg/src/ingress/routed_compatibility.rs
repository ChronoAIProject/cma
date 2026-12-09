//! Forwarding entrypoints retained until the legacy callers migrate.
use super::*;
use crate::ingress::launch::TurnLauncher;

impl RoutedIngress {
    /// Admit an authenticated in-process activity with its original direct target.
    pub async fn admit_activity(&self, request: &LaunchRequest) -> LaunchOutcome {
        let body = Candidate::direct_activity_source(&request.activity);
        let source = VerifiedIngress {
            oversized: body.len() > MAX_SOURCE_BYTES,
            body,
            quote: crate::ingress::quoted_context::Intake::Legacy,
            attributes_signed: true,
            received_at: None,
        };
        self.admit_direct(request, source, &crate::turns::observer::NoopObserver)
            .await
            .unwrap_or_else(LaunchOutcome::Refused)
    }

    #[allow(dead_code)]
    pub(super) async fn admit_compatibility(
        &self,
        request: &LaunchRequest,
        source: VerifiedIngress,
        observer: &dyn ActivityObserver,
    ) -> Result<LaunchOutcome, Problem> {
        self.admit_direct(request, source, observer).await
    }

    pub fn replica_completion_launcher(
        self: &Arc<Self>,
        observer: Arc<dyn ActivityObserver>,
    ) -> Arc<dyn TurnLauncher> {
        self.completion_launcher(observer)
    }
}
