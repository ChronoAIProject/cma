//! Application record and transaction ports for Usage admission history.

use super::*;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::admission_capacity_counts::CountReadError;
use cma_usage::admission_counts::{AdmissionCapacityCounts, PendingHomesObservation};
use cma_usage::admission_history::{
    self, ChangeCodec, HistoryCounts, HistoryRecords, HistorySnapshot, HistoryTransactions,
    VerifiedDrift,
};
use layer2_core::admission::{AdmissionCeilingsChange, ADMISSION_HISTORY_LIMIT};

pub(super) type ReadError = CountReadError<StoreError, super::super::pending_launch_homes::Error>;

#[cfg(test)]
pub(super) use cma_usage::admission_history::change_key;

const CHANGE_CODEC: ChangeCodec<AdmissionCeilingsChange> = ChangeCodec {
    schema_version: DOCUMENT_SCHEMA_VERSION,
    require_current: schema::require_current,
    validate: AdmissionCeilingsChange::validate,
    revision: |record| record.revision,
};

const HISTORY_RECORDS: HistoryRecords<
    AdmissionCeilingsState,
    AdmissionCeilingsChange,
    AdmissionCeilingsRead,
> = HistoryRecords {
    decode_state: from_document,
    ceilings: |state| &state.ceilings,
    change: CHANGE_CODEC,
    finish: |state, history, effective_limits, counts| {
        let read = AdmissionCeilingsRead {
            state,
            history,
            effective_limits,
            counts,
        };
        read.validate()?;
        Ok(read)
    },
    history_limit: ADMISSION_HISTORY_LIMIT as i64,
};

// formal: blocked — Serialize the original canonical history record through MongoDB BSON using the key from admission_history_digits. | ceilings_cas_history_audit_are_atomic_and_independent_of_control_and_settings
pub(super) fn change_document(change: &AdmissionCeilingsChange) -> Result<Document, StoreError> {
    admission_history::change_document(change, &CHANGE_CODEC)
}

struct HistoryPorts<'a>(&'a MongoAdmissionCeilingsStore);

#[async_trait::async_trait]
impl HistoryCounts for HistoryPorts<'_> {
    type CensusError = super::super::pending_launch_homes::Error;

    // formal: blocked — Read the original database counts through admission_read_plan in the supplied MongoDB session. | advisory_counts_use_effective_limits_and_bounded_lower_bounds
    async fn count_for_history(
        &self,
        ceilings: &layer2_core::admission::AdmissionCeilings,
        session: &mut ClientSession,
        readiness: &Result<(), PendingHomesObservation>,
    ) -> Result<
        (
            layer2_core::admission::AdmissionCeilings,
            AdmissionCapacityCounts,
        ),
        ReadError,
    > {
        self.0.read_counts(ceilings, session, readiness).await
    }
}

#[async_trait::async_trait]
impl HistorySnapshot for HistoryPorts<'_> {
    type Read = AdmissionCeilingsRead;

    // formal: blocked — Read the existing MongoDB index readiness for admission_history_census and the proved count schedule. | pending_home_observation_survives_unset_retained_home_ceiling
    async fn readiness(&self) -> Result<(), PendingHomesObservation> {
        self.0.pending_homes.readiness().await
    }

    // formal: blocked — Read the immutable history and counts on the same MongoDB snapshot before admission_history_read selects the next effect. | ceilings_cas_history_audit_are_atomic_and_independent_of_control_and_settings
    async fn read_in(
        &self,
        session: &mut ClientSession,
        readiness: &Result<(), PendingHomesObservation>,
    ) -> Result<Self::Read, ReadError> {
        admission_history::read_history_in(
            &self.0.settings,
            session,
            readiness,
            &HISTORY_RECORDS,
            self,
        )
        .await
    }

    // formal: no decision — Borrow the counts from the exact completed snapshot.
    fn counts(read: &Self::Read) -> &AdmissionCapacityCounts {
        &read.counts
    }

    // formal: blocked — Log the original MongoDB or domain census error after admission_history_read selects refresh. | pending_home_observation_survives_unset_retained_home_ceiling
    fn warn_census_error(error: &Self::CensusError) {
        match error {
            super::super::pending_launch_homes::Error::Driver(error) => {
                tracing::warn!(target: "cma::admission", error = %error, "pending home census unavailable")
            }
            super::super::pending_launch_homes::Error::Domain(error) => {
                tracing::warn!(target: "cma::admission", error = %error, "pending home census unavailable")
            }
        }
    }

    // formal: blocked — Emit the original telemetry using the verified measurements selected by admission_history_commit after MongoDB acknowledges the commit. | pending_home_observation_survives_unset_retained_home_ceiling
    fn report_drift(drift: VerifiedDrift) {
        super::super::pending_launch_homes::report_drift(
            &super::super::pending_launch_homes::Observation {
                pending: drift.pending,
                expected: drift.expected,
                drift: drift.drift,
            },
        );
    }
}

impl MongoAdmissionCeilingsStore {
    // formal: blocked — Supply the original guarded MongoDB transaction to the proved admission history start, read and commit plans. | ceilings_cas_history_audit_are_atomic_and_independent_of_control_and_settings
    pub(super) async fn read_history_snapshot(&self) -> Result<AdmissionCeilingsRead, StoreError> {
        admission_history::read_history_snapshot(
            &self.client,
            &HistoryPorts(self),
            HistoryTransactions {
                attempts: TRANSACTION_ATTEMPTS,
                start: |session| Box::pin(start_transaction(session)),
                abort: |session| Box::pin(session.abort_guarded()),
                commit: |session| Box::pin(commit_transaction(session)),
            },
        )
        .await
    }
}
