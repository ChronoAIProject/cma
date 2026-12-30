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

    // Open proof obligation — Apply the configured policy before consulting the visitor admission count. visitor_allowance_exhausted is verified. The baseline skip, wall clock conversion and async LaunchStore count/authority call order still need a plan contract. Boundary: launch_service_cases::visitor_allowance_refuses_and_replays_through_public_service.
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
// Open proof obligation — Exempt a Sandbox creator and refuse an exhausted visitor using the UTC reset. visitor_allowance_exhausted is verified. Retained capability exemption, visitor_launch_day clock/reset payload and async LaunchStore count/error order still need proof. Boundary: launch_service_cases::visitor_allowance_refuses_and_replays_through_public_service.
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
