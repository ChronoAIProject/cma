//! Read the canonical setting, its bounded history, and the advisory counts in one snapshot.

use super::history_codec::{read_change, ChangeCodec, CHANGE_PREFIX, CHANGE_UPPER};
use crate::{
    admission::AdmissionCeilings,
    admission_capacity_counts::CountReadError,
    admission_counts::{AdmissionCapacityCounts, PendingHomesObservation},
};
use cma_types::StoreError;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use serde::de::DeserializeOwned;

pub struct HistoryRecords<State, Change, Read> {
    pub decode_state: fn(&Document) -> Result<State, StoreError>,
    pub ceilings: fn(&State) -> &AdmissionCeilings,
    pub change: ChangeCodec<Change>,
    pub finish: fn(
        State,
        Vec<Change>,
        AdmissionCeilings,
        AdmissionCapacityCounts,
    ) -> Result<Read, StoreError>,
    pub history_limit: i64,
}

#[async_trait::async_trait]
pub trait HistoryCounts: Sync {
    type CensusError: Send;

    async fn count_for_history(
        &self,
        ceilings: &AdmissionCeilings,
        session: &mut ClientSession,
        readiness: &Result<(), PendingHomesObservation>,
    ) -> Result<
        (AdmissionCeilings, AdmissionCapacityCounts),
        CountReadError<StoreError, Self::CensusError>,
    >;
}

// formal: core — Use the proved key comparison when decoding each MongoDB record before requesting counts in the same session. | completeness_delivery::first_difference
pub async fn read_history_in<State, Change, Read, Counts>(
    settings: &Collection<Document>,
    session: &mut ClientSession,
    readiness: &Result<(), PendingHomesObservation>,
    records: &HistoryRecords<State, Change, Read>,
    counts: &Counts,
) -> Result<Read, CountReadError<StoreError, Counts::CensusError>>
where
    State: Default,
    Change: DeserializeOwned,
    Counts: HistoryCounts,
{
    let state = settings
        .find_one(doc! {"_id": "platform"})
        .session(&mut *session)
        .await
        .map_err(CountReadError::Driver)?
        .as_ref()
        .map(records.decode_state)
        .transpose()
        .map_err(CountReadError::Domain)?
        .unwrap_or_default();
    let mut cursor = settings
        .find(doc! {"_id": {"$gte": CHANGE_PREFIX, "$lt": CHANGE_UPPER}})
        .sort(doc! {"_id": -1_i32})
        .limit(records.history_limit)
        .session(&mut *session)
        .await
        .map_err(CountReadError::Driver)?;
    let mut history = Vec::new();
    while cursor
        .advance(&mut *session)
        .await
        .map_err(CountReadError::Driver)?
    {
        let row = cursor
            .deserialize_current()
            .map_err(CountReadError::Driver)?;
        history.push(read_change(row, &records.change).map_err(CountReadError::Domain)?);
    }
    let (effective_limits, counts) = counts
        .count_for_history((records.ceilings)(&state), session, readiness)
        .await?;
    (records.finish)(state, history, effective_limits, counts).map_err(CountReadError::Domain)
}
