//! Application decoders and census for the Usage capacity reader.

use super::{history, ApplyError, MongoAdmissionCeilingsStore};
use crate::store::{launch_home_capacity, pending_launch_homes, registration_capacity};
use cma_usage::admission::AdmissionCeilings;
use cma_usage::admission_capacity_counts::{
    self, CountReadError, CountReadPorts, PendingHomeCensus, PendingHomeMeasurements,
};
use cma_usage::admission_counts::{AdmissionCapacityCounts, PendingHomesObservation};
use mongodb::ClientSession;

struct PendingCensus<'a>(&'a pending_launch_homes::PendingLaunchHomes);

#[async_trait::async_trait]
impl PendingHomeCensus for PendingCensus<'_> {
    type Error = pending_launch_homes::Error;

    // formal: blocked — Read the MongoDB pending-home census on the exact session selected by admission_read_plan. | pending_home_observation_survives_unset_retained_home_ceiling
    async fn observe(
        &self,
        session: &mut ClientSession,
    ) -> Result<PendingHomeMeasurements, Self::Error> {
        let observation = self.0.observe_in(session).await?;
        Ok(PendingHomeMeasurements {
            expected: observation.expected,
            drift: observation.drift,
        })
    }
}

impl MongoAdmissionCeilingsStore {
    // formal: blocked — Delegate MongoDB reads to the proved admission_read_plan and preserve each driver, decoder and census error at the existing history boundary. | advisory_counts_use_effective_limits_and_bounded_lower_bounds
    pub(super) async fn read_counts(
        &self,
        ceilings: &AdmissionCeilings,
        session: &mut ClientSession,
        readiness: &Result<(), PendingHomesObservation>,
    ) -> Result<(AdmissionCeilings, AdmissionCapacityCounts), history::ReadError> {
        admission_capacity_counts::read_counts(
            &self.database,
            session,
            ceilings,
            self.deployment_limit,
            readiness,
            CountReadPorts {
                pending_homes: launch_home_capacity::pending_homes,
                registration_count: registration_capacity::registration_count,
                census: &PendingCensus(&self.pending_homes),
            },
        )
        .await
        .map_err(|error| match error {
            CountReadError::Driver(error) => ApplyError::Driver(error).into(),
            CountReadError::Domain(error) => ApplyError::Domain(error).into(),
            CountReadError::Census(error) => history::ReadError::Census(error),
        })
    }
}
