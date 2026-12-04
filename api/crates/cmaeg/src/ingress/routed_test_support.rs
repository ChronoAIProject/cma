//! Admission adapter for transport fixtures that record verified launches.
use super::*;

impl IngressState {
    /// Route verified HTTP intake to this fixture's launcher. Real routed state,
    /// when supplied, takes precedence. Native Discord still requires its inbox.
    #[doc(hidden)]
    pub fn with_test_routed_admission(mut self) -> Self {
        self.test_routed_admission = true;
        self
    }
}

pub(super) async fn admit(
    state: &IngressState,
    request: &LaunchRequest,
    source: Option<VerifiedIngress>,
) -> Result<LaunchOutcome, Problem> {
    let source = source.ok_or_else(|| {
        Problem::new(
            ProblemCode::Internal,
            503,
            "verified_ingress_bytes_unavailable",
        )
    })?;
    if source.oversized {
        return Err(admission_problem(AdmissionError::TooLarge));
    }
    if crate::ingress::telegram::member_joins::is_member_join(&request.activity) {
        return Err(Problem::new(
            ProblemCode::ProviderUnavailable,
            503,
            "telegram_member_join_durable_admission_unavailable",
        ));
    }
    if ordinary(request) && telegram::opted_in(request) {
        return Err(Problem::new(
            ProblemCode::ProviderUnavailable,
            503,
            "telegram_message_events_durable_admission_unavailable",
        ));
    }
    if let Some(refusal) = custom::refusal(request) {
        return Ok(refusal);
    }
    validate_legacy_command(request)?;
    drop(source);
    Ok(state.launcher.launch(request.clone()).await)
}
