//! Read the platform spend view and append cloud observations in the supplied session.

use std::{
    future::Future,
    time::{Duration, UNIX_EPOCH},
};

use futures_util::future::BoxFuture;
use mongodb::{
    bson::{doc, Document},
    error::Error as MongoError,
    Client, ClientSession, Collection,
};

use crate::admission::AdmissionCeilings;
use crate::budget::{
    BudgetError, CloudObservation, CloudObservationInput, Evaluation, ObservationError,
    OperatorAdmissionState, PlatformAdmissionState, PlatformBudgetPolicy, PlatformPeriodLedger,
    PlatformSpendState,
};
use crate::budget_period_storage::PeriodState;
use crate::budget_spend_ledger_rules::{
    budget_spend_admission_state, budget_spend_policy, budget_spend_read_state,
    budget_spend_settings_decode, cloud_observation_key, cloud_observation_period,
    cloud_observation_record, cloud_observation_write, BudgetSpendEvidence,
    BudgetSpendSettingsFields, CloudObservationWrite,
};
use crate::budget_transition_rules::{budget_transition_commit_result, BudgetTransitionCommit};

pub use crate::budget_stop_authority::PlatformStopTransaction as CloudObservationTransaction;

pub type BudgetSpendSettings = BudgetSpendSettingsFields<
    PlatformBudgetPolicy,
    OperatorAdmissionState,
    Result<AdmissionCeilings, ()>,
>;

// formal: core — Carry the actual settings decode result after the existing plain MongoDB read. | budget_spend_ledger_rules::budget_spend_settings_decode
pub async fn read_spend_settings(
    settings: &Collection<Document>,
    decode: fn(&Document) -> Result<BudgetSpendSettings, BudgetError>,
) -> Result<Option<BudgetSpendSettings>, BudgetError> {
    let row = settings
        .find_one(doc! {"_id": "platform"})
        .await
        .map_err(|_| BudgetError::Unavailable)?;
    budget_spend_settings_decode(row.as_ref().map(decode))
}

// formal: core — Read the configured period and preserve the actual control and ceilings from the same settings read. | budget_spend_ledger_rules::budget_spend_admission_state
pub async fn read_spend_admission<R>(
    read: Option<BudgetSpendSettings>,
    now: u64,
    read_period: impl FnOnce(u64) -> R,
) -> Result<(PlatformAdmissionState, Result<AdmissionCeilings, ()>), BudgetError>
where
    R: Future<Output = Result<Option<PeriodState>, BudgetError>>,
{
    let Some(settings) = read else {
        return Ok((
            budget_spend_admission_state(None, OperatorAdmissionState::Open),
            Ok(AdmissionCeilings::default()),
        ));
    };
    let admission = match settings.platform {
        Some(platform) => {
            let start = platform.period_bounds()?.0;
            let ledger = match read_period(start).await? {
                Some(state) => state.ledger,
                None => PlatformPeriodLedger::open(&platform, settings.revision)?,
            };
            Some(ledger.admission_state(&platform, settings.revision, now)?)
        }
        None => None,
    };
    Ok((
        budget_spend_admission_state(admission, settings.operator_control),
        settings.ceilings,
    ))
}

// formal: core — Use the selected settings revision and preserve the actual optional balances and levels in the spend result. | budget_spend_ledger_rules::budget_spend_read_state
pub async fn read_spend_state<R>(
    read: Option<BudgetSpendSettings>,
    now: u64,
    read_period: impl FnOnce(u64) -> R,
) -> Result<PlatformSpendState, BudgetError>
where
    R: Future<Output = Result<Option<PeriodState>, BudgetError>>,
{
    let (platform, revision) =
        budget_spend_policy(read.map(|settings| (settings.platform, settings.revision)));
    let evidence = if let Some(platform) = platform {
        let ledger = read_period(platform.period_bounds()?.0)
            .await?
            .map(|state| state.ledger);
        Some(BudgetSpendEvidence {
            levels: platform.levels().ok(),
            committed: ledger
                .as_ref()
                .and_then(|ledger| ledger.committed(&platform, now).ok()),
            ledger,
        })
    } else {
        None
    };
    Ok(budget_spend_read_state(revision, evidence))
}

// formal: core — Ensure and read the original enabled period before passing its settings and accounting snapshot to persistence. | budget_spend_ledger_rules::budget_spend_policy
pub async fn evaluate_spend<R>(
    read: Option<BudgetSpendSettings>,
    now: u64,
    ensure_period: impl AsyncFnOnce(&PlatformBudgetPolicy, u64) -> Result<(), BudgetError>,
    read_period: impl FnOnce(u64) -> R,
    persist: impl AsyncFnOnce(
        &PlatformBudgetPolicy,
        u64,
        PeriodState,
        u64,
    ) -> Result<Option<Evaluation>, BudgetError>,
) -> Result<Option<Evaluation>, BudgetError>
where
    R: Future<Output = Result<Option<PeriodState>, BudgetError>>,
{
    let (platform, revision) =
        budget_spend_policy(read.map(|settings| (settings.platform, settings.revision)));
    let Some(platform) = platform else {
        return Ok(None);
    };
    ensure_period(&platform, revision).await?;
    let start = platform.period_bounds()?.0;
    let period = read_period(start).await?.ok_or(BudgetError::Unavailable)?;
    persist(&platform, revision, period, now).await
}

pub enum CloudObservationAttempt {
    Retry,
    Refused(ObservationError),
}

pub struct CloudObservationStore<'a> {
    pub rows: &'a Collection<Document>,
    pub schema_version: i64,
}

pub struct CloudObservationPorts<Read, Load, Fence, Save> {
    pub read_settings: Read,
    pub decode: fn(&Document) -> Result<CloudObservation, CloudObservationAttempt>,
    pub driver_error: fn(MongoError) -> CloudObservationAttempt,
    pub load_period: Load,
    pub fence_settings: Fence,
    pub save_period: Save,
}

// formal: core — Use the decoded observation and exact period coordinates, then stage the insert and period write in the caller's MongoDB session. | budget_spend_ledger_rules::cloud_observation_write
pub async fn write_cloud_observation(
    store: CloudObservationStore<'_>,
    input: CloudObservationInput,
    now: u64,
    session: &mut ClientSession,
    ports: CloudObservationPorts<
        impl AsyncFnOnce(
            &mut ClientSession,
        )
            -> Result<Option<(Option<PlatformBudgetPolicy>, u64)>, CloudObservationAttempt>,
        impl AsyncFnOnce(
            &PlatformBudgetPolicy,
            u64,
            &mut ClientSession,
        ) -> Result<PeriodState, CloudObservationAttempt>,
        impl AsyncFnOnce(&mut ClientSession) -> Result<(), CloudObservationAttempt>,
        impl AsyncFnOnce(&PeriodState, &mut ClientSession) -> Result<(), CloudObservationAttempt>,
    >,
) -> Result<(), CloudObservationAttempt> {
    use CloudObservationAttempt::Refused;
    let invalid = || Refused(ObservationError::Invalid);
    let (platform, revision) = budget_spend_policy((ports.read_settings)(session).await?);
    let platform = platform.ok_or_else(invalid)?;
    let (start, end) = platform.period_bounds().map_err(|_| invalid())?;
    if !cloud_observation_period(input.observed_through, start, end) {
        return Err(invalid());
    }

    // Adjacent periods share a boundary timestamp and use different keys.
    let at = |seconds| cma_types::rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds));
    let key = cloud_observation_key(&at(start), &at(input.observed_through));
    let row = store
        .rows
        .find_one(doc! {"_id": &key})
        .session(&mut *session)
        .await
        .map_err(ports.driver_error)?;
    let retained_units = row
        .as_ref()
        .map(ports.decode)
        .transpose()?
        .map(|retained| retained.units);
    match cloud_observation_write(retained_units, input.units) {
        CloudObservationWrite::Insert => {}
        CloudObservationWrite::Replay => return Ok(()),
        CloudObservationWrite::Conflict => return Err(Refused(ObservationError::Conflict)),
    }

    let observation = cloud_observation_record(input.observed_through, input.units, now, revision);
    let record = mongodb::bson::serialize_to_bson(&observation)
        .map_err(|_| Refused(ObservationError::Unavailable))?;
    store
        .rows
        .insert_one(doc! {
            "_id": &key, "document_schema_version": store.schema_version, "record": record,
        })
        .session(&mut *session)
        .await
        .map_err(ports.driver_error)?;
    let mut ledger = (ports.load_period)(&platform, revision, session).await?;
    if ledger.counters.is_some() {
        (ports.fence_settings)(session).await?;
    }
    ledger
        .ledger
        .record_cloud(observation)
        .map_err(|_| invalid())?;
    (ports.save_period)(&ledger, session).await
}

// formal: core — Use the actual guarded commit disposition and the original attempt budget for each new MongoDB session. | budget_transition_rules::budget_transition_commit_result
pub async fn observe_cloud<C>(
    client: &Client,
    context: &C,
    attempts: usize,
    mut transaction: CloudObservationTransaction<
        impl AsyncFnMut(usize),
        impl AsyncFnMut(&mut ClientSession) -> Result<(), MongoError>,
        impl AsyncFnMut(&mut ClientSession) -> BudgetTransitionCommit,
        impl AsyncFnMut(&mut ClientSession) -> Result<(), MongoError>,
    >,
    mut write: impl for<'a> FnMut(
        &'a C,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), CloudObservationAttempt>>,
) -> Result<(), ObservationError> {
    use CloudObservationAttempt::{Refused, Retry};
    for attempt in 0..attempts {
        (transaction.backoff)(attempt).await;
        let mut session = client
            .start_session()
            .await
            .map_err(|_| ObservationError::Unavailable)?;
        (transaction.start)(&mut session)
            .await
            .map_err(|_| ObservationError::Unavailable)?;
        match write(context, &mut session).await {
            Ok(()) => {
                match budget_transition_commit_result((transaction.commit)(&mut session).await) {
                    Some(true) => return Ok(()),
                    Some(false) => continue,
                    None => return Err(ObservationError::Unavailable),
                }
            }
            Err(error) => {
                let _ = (transaction.abort)(&mut session).await;
                match error {
                    Retry => continue,
                    Refused(error) => return Err(error),
                }
            }
        }
    }
    Err(ObservationError::Unavailable)
}
