use layer2_core::{now_rfc3339, seconds_from_rfc3339, Caller, Capability};

use super::launch_service_support::store_error;
use super::{
    visitor_launch_day, LaunchAdmissionPolicy, LaunchService, LaunchServiceError, LaunchStore,
};
use crate::rules::visitor_allowance_exhausted;

impl LaunchService {
    // formal: no decision — Copy the service with the supplied admission policy.
    pub fn with_admission_policy(
        &self,
        admission_policy: LaunchAdmissionPolicy,
    ) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            admission_policy,
            ..self.clone()
        })
    }

    // formal: blocked — Apply the configured policy before consulting the visitor admission count | async clock and store | The count threshold is proved but the live clock projection and store order are open | launch_service_cases::visitor_allowance::exhausted_visitor_is_refused_before_profiles_or_connections
    pub(super) async fn check_visitor_allowance(
        &self,
        caller: &Caller,
        limit: u32,
    ) -> Result<(), LaunchServiceError> {
        if self.admission_policy == LaunchAdmissionPolicy::Baseline {
            return Ok(());
        }
        let now = seconds_from_rfc3339(&now_rfc3339())
            .ok_or_else(|| LaunchServiceError::Unavailable("Launch clock is unavailable".into()))?;
        refuse_exhausted_visitor(self.launches.as_ref(), caller, limit, now).await
    }
}

/// Avoid expensive dependencies after the monotonically increasing count is spent.
/// Admission remains authoritative; a concurrent limit increase can cause one
/// refusal using the previously read policy.
// formal: blocked — Exempt a Sandbox creator and refuse an exhausted visitor using the UTC reset | async clock and store | The used-count predicate is proved; capability, timestamp and refusal payload wiring are open | launch_service_cases::visitor_allowance::sandbox_creator_is_never_refused_by_visitor_allowance
pub(super) async fn refuse_exhausted_visitor(
    launches: &dyn LaunchStore,
    caller: &Caller,
    limit: u32,
    now_seconds: u64,
) -> Result<(), LaunchServiceError> {
    if caller.authorization.allows(Capability::CreateSandbox) {
        return Ok(());
    }
    let (day, reset_at) = visitor_launch_day(now_seconds);
    let used = launches
        .visitor_launches_admitted(&caller.subject, day)
        .await
        .map_err(store_error)?;
    if visitor_allowance_exhausted(used, limit) {
        return Err(LaunchServiceError::VisitorQuota { limit, reset_at });
    }
    Ok(())
}
