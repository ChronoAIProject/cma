//! Convert, reserve and settle platform budget balances in the supplied transaction.

use cma_types::SubjectId;
use mongodb::{bson::Document, error::Error as MongoError, ClientSession, Collection};

use crate::budget::{BudgetError, PlatformPeriodLedger};
use crate::budget_counter_accounting_rules::{
    budget_counter_mirror_plan, budget_counter_reservation_writes_root, budget_counter_seed_rows,
    budget_counter_selected, budget_counter_should_convert, BudgetCounterMirror,
};
use crate::budget_counter_rules::{budget_counter_revision, BudgetCounterChange};
use crate::budget_counters::{partition, Counter};

#[derive(Clone, Copy)]
pub struct Charge {
    pub start: u64,
    pub shard: Option<u16>,
}

pub struct CounterConversion<'a> {
    pub rows: &'a Collection<Document>,
    pub enabled: bool,
    pub schema_version: i64,
    pub ledger: &'a mut PlatformPeriodLedger,
    pub counters: &'a mut Option<Vec<Counter>>,
}

pub struct CounterReservation<'a> {
    pub start: u64,
    pub owner: &'a SubjectId,
    pub counters: Option<&'a [Counter]>,
    pub liability: u64,
    pub metadata_changed: bool,
}

pub struct CounterMirrorPorts<ReadCounter, ReadPeriod, SaveCounter, SavePeriod, Fence> {
    pub read_counter: ReadCounter,
    pub read_period: ReadPeriod,
    pub save_counter: SaveCounter,
    pub save_period: SavePeriod,
    pub fence_settings: Fence,
}

/// Conversion shares the admission's settings fence and transaction.
// formal: core — Convert the actual enabled legacy snapshot and seed every original shard inside the same MongoDB transaction. | budget_counter_accounting_rules::budget_counter_should_convert
pub async fn activate<E>(
    input: CounterConversion<'_>,
    session: &mut ClientSession,
    save_period: impl AsyncFnOnce(
        &PlatformPeriodLedger,
        &[Counter],
        &mut ClientSession,
    ) -> Result<(), E>,
    budget_error: fn(BudgetError) -> E,
    driver_error: fn(MongoError) -> E,
) -> Result<(), E> {
    if !budget_counter_should_convert(input.enabled, input.counters.as_ref()) {
        return Ok(());
    }
    let counters: Vec<_> = budget_counter_seed_rows(
        input.ledger.period_start,
        input.ledger.spent,
        input.ledger.reserved,
    )
    .into_iter()
    .map(|seed| Counter {
        period_start: seed.period_start,
        shard: seed.shard,
        spent: seed.spent,
        reserved: seed.reserved,
        revision: seed.revision,
    })
    .collect();
    let documents = counters
        .iter()
        .map(|counter| counter.document(input.schema_version))
        .collect::<Result<Vec<_>, _>>()
        .map_err(budget_error)?;
    input
        .rows
        .insert_many(documents)
        .session(&mut *session)
        .await
        .map_err(driver_error)?;
    let counters = input.counters.insert(counters);
    save_period(input.ledger, counters, session).await?;
    let (_, revision) = budget_counter_revision(input.ledger.revision)
        .ok_or_else(|| budget_error(BudgetError::Unavailable))?;
    input.ledger.revision = revision;
    tracing::debug!(
        event = "platform_counter_conversion",
        "prepared bounded counter layout in admission transaction"
    );
    Ok(())
}

/// The caller has already checked the sum under the settings write fence.
// formal: core — Reserve on the actual owner shard and write the root only for root accounting or changed metadata. | budget_counter_accounting_rules::budget_counter_reservation_writes_root
pub async fn reserve<E>(
    input: CounterReservation<'_>,
    session: &mut ClientSession,
    save_counter: impl AsyncFnOnce(&Counter, &mut ClientSession) -> Result<(), E>,
    save_period: impl AsyncFnOnce(&mut ClientSession) -> Result<(), E>,
    budget_error: fn(BudgetError) -> E,
) -> Result<Charge, E> {
    let shard = if let Some(counters) = input.counters {
        let shard = partition(input.owner);
        let mut counter = budget_counter_selected(Some(counters), shard)
            .expect("the period snapshot contains every counter shard")
            .clone();
        BudgetCounterChange {
            retained: input.liability,
            ..Default::default()
        }
        .apply(&mut counter.spent, &mut counter.reserved)
        .map_err(budget_error)?;
        save_counter(&counter, session).await?;
        Some(shard)
    } else {
        None
    };
    if budget_counter_reservation_writes_root(shard, input.metadata_changed) {
        save_period(session).await?;
    }
    Ok(Charge {
        start: input.start,
        shard,
    })
}

// formal: core — Route the original period and shard, preserving the additional fence on a strict net increase. | budget_counter_accounting_rules::budget_counter_mirror_plan
pub async fn mirror<E>(
    start: Option<u64>,
    shard: Option<u16>,
    change: BudgetCounterChange,
    session: &mut ClientSession,
    ports: CounterMirrorPorts<
        impl AsyncFnOnce(u64, u16, &mut ClientSession) -> Result<Counter, E>,
        impl AsyncFnOnce(
            u64,
            &mut ClientSession,
        ) -> Result<Option<(PlatformPeriodLedger, Option<Vec<Counter>>)>, E>,
        impl AsyncFnOnce(&Counter, &mut ClientSession) -> Result<(), E>,
        impl AsyncFnOnce(PlatformPeriodLedger, &mut ClientSession) -> Result<(), E>,
        impl AsyncFnOnce(&str, &mut ClientSession) -> Result<(), E>,
    >,
    budget_error: fn(BudgetError) -> E,
) -> Result<(), E> {
    let mut counter = match budget_counter_mirror_plan(start, shard) {
        BudgetCounterMirror::Ignore => return Ok(()),
        BudgetCounterMirror::RejectUnboundShard => {
            return Err(budget_error(BudgetError::Unavailable))
        }
        BudgetCounterMirror::Shard(start, shard) => {
            (ports.read_counter)(start, shard, session).await?
        }
        BudgetCounterMirror::Period(start) => {
            let (mut ledger, counters) = (ports.read_period)(start, session)
                .await?
                .ok_or_else(|| budget_error(BudgetError::Unavailable))?;
            // Legacy reservations move together to partition zero after conversion.
            match budget_counter_selected(counters.as_deref(), 0) {
                Some(counter) => counter.clone(),
                None => {
                    change
                        .apply(&mut ledger.spent, &mut ledger.reserved)
                        .map_err(budget_error)?;
                    return (ports.save_period)(ledger, session).await;
                }
            }
        }
    };
    if change.increases_total() {
        (ports.fence_settings)("platform_counter_increase_fence", session).await?;
    }
    change
        .apply(&mut counter.spent, &mut counter.reserved)
        .map_err(budget_error)?;
    (ports.save_counter)(&counter, session).await
}
