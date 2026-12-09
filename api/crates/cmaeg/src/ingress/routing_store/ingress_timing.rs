use super::{AdmittedPlan, Candidate, PlanStore};
use crate::telemetry::timing::IngressTiming;
use std::time::Duration;

/// Local measurement hints have no role in admission or execution authority.
/// Both capacity and lifetime are bounded when admission or scheduling fails.
#[derive(Clone)]
pub(super) struct LocalTimings(moka::sync::Cache<(String, String), IngressTiming>);

impl Default for LocalTimings {
    fn default() -> Self {
        Self(
            moka::sync::Cache::builder()
                .max_capacity(4096)
                .time_to_live(Duration::from_secs(600))
                .build(),
        )
    }
}

impl PlanStore {
    pub(crate) fn remember_candidate_timing(
        &self,
        candidate: &Candidate,
        timing: Option<&IngressTiming>,
    ) {
        self.ingress_timings.remember(
            &candidate.manifest.id,
            &candidate.manifest.request_hash,
            timing,
        );
    }

    pub(crate) fn remember_ingress_timing(
        &self,
        plan: &AdmittedPlan,
        timing: Option<&IngressTiming>,
    ) {
        self.ingress_timings
            .remember(&plan.admission_id, &plan.request_hash, timing);
    }

    pub(crate) fn ingress_timing(&self, plan: &AdmittedPlan) -> Option<IngressTiming> {
        self.ingress_timings
            .0
            .get(&(plan.admission_id.clone(), plan.request_hash.clone()))
    }
}

impl LocalTimings {
    pub(super) fn remember(
        &self,
        admission: &str,
        request_hash: &str,
        timing: Option<&IngressTiming>,
    ) {
        if let Some(timing) = timing {
            self.0
                .get_with((admission.into(), request_hash.into()), || timing.clone());
        }
    }
}
