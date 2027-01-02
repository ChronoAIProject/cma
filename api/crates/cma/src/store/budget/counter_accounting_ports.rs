//! Supply existing root and counter I/O to Usage's platform budget accounting.

use cma_usage::budget::PlatformPeriodLedger;
use cma_usage::budget_counter_accounting::{
    self as usage, CounterConversion, CounterMirrorPorts, CounterReservation,
};
use mongodb::ClientSession;

use super::counters::{self, Change, Counter};
use super::period::{fence_settings, read_period, save_period};
use super::period_storage::PeriodState;
use super::{domain, ApplyError, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};

pub(super) use cma_usage::budget_counter_accounting::Charge;

// formal: core — Supply the original snapshot fields, schema version and root save to Usage. | cma_usage::budget_counter_accounting_rules::budget_counter_should_convert
pub(super) async fn activate(
    store: &MongoSandboxStore,
    state: &mut PeriodState,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    usage::activate(
        CounterConversion {
            rows: &store.model_budget,
            enabled: store.platform_counter_shards,
            schema_version: DOCUMENT_SCHEMA_VERSION,
            ledger: &mut state.ledger,
            counters: &mut state.counters,
        },
        session,
        async |ledger: &PlatformPeriodLedger, counters: &[Counter], session: &mut ClientSession| {
            let state = PeriodState {
                ledger: ledger.clone(),
                counters: Some(counters.to_vec()),
            };
            save_period(store, &state, session).await
        },
        domain,
        ApplyError::Driver,
    )
    .await
}

// formal: core — Use the existing counter and root saves for the Usage reservation plan. | cma_usage::budget_counter_accounting_rules::budget_counter_reservation_writes_root
pub(super) async fn reserve(
    store: &MongoSandboxStore,
    state: &PeriodState,
    owner: &layer2_core::SubjectId,
    liability: u64,
    metadata_changed: bool,
    session: &mut ClientSession,
) -> Result<Charge, ApplyError> {
    usage::reserve(
        CounterReservation {
            start: state.ledger.period_start,
            owner,
            counters: state.counters.as_deref(),
            liability,
            metadata_changed,
        },
        session,
        async |counter: &Counter, session: &mut ClientSession| {
            counters::save(&store.model_budget, counter, session).await
        },
        async |session: &mut ClientSession| save_period(store, state, session).await,
        domain,
    )
    .await
}

// formal: core — Supply guarded reads, writes and the settings fence on the original session. | cma_usage::budget_counter_accounting_rules::budget_counter_mirror_plan
pub(super) async fn mirror(
    store: &MongoSandboxStore,
    start: Option<u64>,
    shard: Option<u16>,
    change: Change,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    usage::mirror(
        start,
        shard,
        change,
        session,
        CounterMirrorPorts {
            read_counter: async |start, shard, session: &mut ClientSession| {
                counters::read_one(&store.model_budget, start, shard, session).await
            },
            read_period: async |start, session: &mut ClientSession| {
                read_period(&store.model_budget, start, session)
                    .await
                    .map(|state| state.map(|state| (state.ledger, state.counters)))
            },
            save_counter: async |counter: &Counter, session: &mut ClientSession| {
                counters::save(&store.model_budget, counter, session).await
            },
            save_period: async |ledger, session: &mut ClientSession| {
                save_period(store, &PeriodState::from(ledger), session).await
            },
            fence_settings: async |name: &str, session: &mut ClientSession| {
                fence_settings(&store.budget_settings, name, session).await
            },
        },
        domain,
    )
    .await
}
