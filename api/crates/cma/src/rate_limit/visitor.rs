//! Daily visitor Launch quota, separate from HTTP request-rate budgets.

use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use layer1_public::rest::{LaunchQuota, LaunchQuotaError, LaunchQuotaPermit, LaunchQuotaRefusal};
use layer2_core::{Caller, Capability, PlatformSettingsService, SubjectId};

use super::RateLimiters;

const UTC_DAY_SECONDS: u64 = 24 * 60 * 60;
const VISITOR_QUOTA_KEY_PREFIX: &str = "trigger-visitor:";

/// CMA's live-settings adapter for the public Launch quota boundary.
#[allow(dead_code)] // Constructed by the Trigger route composition that consumes this slice.
pub(crate) struct CmaLaunchQuota {
    limiters: Arc<RateLimiters>,
    settings: Arc<PlatformSettingsService>,
    clock: Arc<dyn Fn() -> SystemTime + Send + Sync>,
}

impl CmaLaunchQuota {
    #[allow(dead_code)] // Constructed by the Trigger route composition that consumes this slice.
    pub(crate) fn new(limiters: Arc<RateLimiters>, settings: Arc<PlatformSettingsService>) -> Self {
        Self {
            limiters,
            settings,
            clock: Arc::new(SystemTime::now),
        }
    }

    #[cfg(test)]
    pub(super) fn with_clock(
        limiters: Arc<RateLimiters>,
        settings: Arc<PlatformSettingsService>,
        clock: impl Fn() -> SystemTime + Send + Sync + 'static,
    ) -> Self {
        Self {
            limiters,
            settings,
            clock: Arc::new(clock),
        }
    }
}

#[async_trait::async_trait]
impl LaunchQuota for CmaLaunchQuota {
    async fn reserve(&self, caller: &Caller) -> Result<LaunchQuotaPermit, LaunchQuotaError> {
        // Production admits the daily quota in the same durable transaction as
        // the Launch. A cancelled response cannot lose or release that charge.
        if self.limiters.shared.is_some() {
            return Ok(LaunchQuotaPermit::unmetered());
        }
        if !is_visitor(caller) {
            return Ok(LaunchQuotaPermit::unmetered());
        }
        let settings = self.settings.current().await.map_err(|error| {
            tracing::error!(error = %error, "could not read visitor Launch quota");
            LaunchQuotaError::Unavailable
        })?;
        let reservation = self
            .limiters
            .admit_visitor_launch(
                &caller.subject,
                settings.settings.limits.visitor_max_launches_per_day,
                (self.clock)(),
            )
            .map_err(LaunchQuotaError::ResourceQuota)?;
        Ok(LaunchQuotaPermit::reserved(move |created| {
            if created {
                reservation.commit();
            }
        }))
    }
}

fn is_visitor(caller: &Caller) -> bool {
    caller.authorization.allows(Capability::LaunchTriggers)
        && !caller.authorization.allows(Capability::CreateSandbox)
}

impl RateLimiters {
    /// Atomically reserve one newly-created visitor Launch against a live limit.
    pub(crate) fn admit_visitor_launch(
        self: &Arc<Self>,
        subject: &SubjectId,
        limit: u32,
        now: SystemTime,
    ) -> Result<VisitorLaunchReservation, LaunchQuotaRefusal> {
        let (utc_day, reset_at) = utc_day_window(now);
        self.visitor_launches
            .reserve(visitor_quota_key(subject), utc_day, limit)
            .ok_or_else(|| LaunchQuotaRefusal::visitor_launches(limit, reset_at))
    }
}

pub(crate) type VisitorLaunchReservation = cma_kit_http::window::WindowReservation<String>;

pub(crate) fn visitor_quota_key(subject: &SubjectId) -> String {
    format!("{VISITOR_QUOTA_KEY_PREFIX}{}", subject.as_str())
}

fn utc_day_window(now: SystemTime) -> (u64, SystemTime) {
    let elapsed = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let utc_day = elapsed.as_secs() / UTC_DAY_SECONDS;
    let reset_seconds = utc_day.saturating_add(1).saturating_mul(UTC_DAY_SECONDS);
    let reset_at = UNIX_EPOCH
        .checked_add(Duration::from_secs(reset_seconds))
        .unwrap_or(now);
    (utc_day, reset_at)
}
