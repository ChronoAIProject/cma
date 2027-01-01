//! Operator-only bounded observations from an existing MongoDB snapshot.

use crate::{
    admission::AdmissionCeilings,
    admission_count_rules::{
        admission_capacity_count, admission_count_bound, admission_read_plan,
        admission_registration_count, admission_retained_count, CapacityRead,
    },
    admission_counts::{AdmissionCapacityCounts, PendingHomesObservation},
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::Hint,
    ClientSession, Database,
};
use std::time::Duration;

pub enum CountReadError<Domain, Census> {
    Driver(mongodb::error::Error),
    Domain(Domain),
    Census(Census),
}

pub struct PendingHomeMeasurements {
    pub expected: u64,
    pub drift: i64,
}

#[async_trait::async_trait]
pub trait PendingHomeCensus: Send + Sync {
    type Error;

    async fn observe(
        &self,
        session: &mut ClientSession,
    ) -> Result<PendingHomeMeasurements, Self::Error>;
}

pub struct CountReadPorts<'a, Domain, Census> {
    pub pending_homes: fn(Option<&Document>) -> Result<u64, Domain>,
    pub registration_count: fn(&Document) -> Result<u64, Domain>,
    pub census: &'a dyn PendingHomeCensus<Error = Census>,
}

const COUNT_DEADLINE: Duration = Duration::from_secs(3);

// formal: core — Execute the proved ordered read plan in the supplied MongoDB snapshot and preserve the pending-census error separately. | admission_count_rules::admission_read_plan
pub async fn read_counts<Domain, Census>(
    database: &Database,
    session: &mut ClientSession,
    ceilings: &AdmissionCeilings,
    deployment_limit: u16,
    readiness: &Result<(), PendingHomesObservation>,
    ports: CountReadPorts<'_, Domain, Census>,
) -> Result<(AdmissionCeilings, AdmissionCapacityCounts), CountReadError<Domain, Census>> {
    let mut effective = ceilings.clone();
    effective.retained_homes = ceilings.effective_retained_homes(deployment_limit);
    let plan = admission_read_plan(
        readiness.is_ok(),
        ceilings.registrations,
        effective.retained_homes,
        ceilings.active_sessions,
    );
    let mut counts = AdmissionCapacityCounts::default();
    for step in plan {
        match step {
            CapacityRead::PendingFence => {
                let fence = database
                    .collection::<Document>("sandbox_admissions")
                    .find_one(doc! {"_id": {"scope": "global_sandbox_capacity"}})
                    .max_time(COUNT_DEADLINE)
                    .session(&mut *session)
                    .await
                    .map_err(CountReadError::Driver)?;
                counts.pending_launch_homes =
                    (ports.pending_homes)(fence.as_ref()).map_err(CountReadError::Domain)?;
                if let Err(observation) = readiness {
                    counts.pending_homes = observation.clone();
                }
            }
            CapacityRead::PendingCensus => {
                let observed = ports
                    .census
                    .observe(session)
                    .await
                    .map_err(CountReadError::Census)?;
                counts.pending_homes = PendingHomesObservation::Verified {
                    expected_pending_launch_homes: observed.expected,
                    pending_launch_homes_drift: observed.drift,
                };
            }
            CapacityRead::Registrations(limit) => {
                let row = database
                    .collection::<Document>("sandbox_admissions")
                    .find_one(doc! {"_id": {"scope": "registration_capacity"}})
                    .max_time(COUNT_DEADLINE)
                    .session(&mut *session)
                    .await
                    .map_err(CountReadError::Driver)?;
                let used = row
                    .as_ref()
                    .map(ports.registration_count)
                    .transpose()
                    .map_err(CountReadError::Domain)?;
                counts.registrations = Some(admission_registration_count(used, limit));
            }
            CapacityRead::RetainedHomes(limit) => {
                let count = database
                    .collection::<Document>("sandboxes")
                    .count_documents(doc! {"retired_at": Bson::Null})
                    .hint(Hint::Name("sandboxes_global_live".into()))
                    .limit(admission_count_bound(limit))
                    .max_time(COUNT_DEADLINE)
                    .session(&mut *session)
                    .await
                    .map_err(CountReadError::Driver)?;
                counts.retained_homes = Some(admission_retained_count(
                    count,
                    counts.pending_launch_homes,
                    limit,
                ));
            }
            CapacityRead::ActiveSessions(limit) => {
                let count = database
                    .collection::<Document>("agents")
                    .count_documents(doc! {"status": {"$in": ["working", "waiting_approval"]}})
                    .hint(Hint::Keys(doc! {"status": 1, "_id": 1}))
                    .limit(admission_count_bound(limit))
                    .max_time(COUNT_DEADLINE)
                    .session(&mut *session)
                    .await
                    .map_err(CountReadError::Driver)?;
                counts.active_sessions = Some(admission_capacity_count(count, limit));
            }
            CapacityRead::Skip => {}
        }
    }
    Ok((effective, counts))
}
