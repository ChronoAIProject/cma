//! Persist a platform period and read the exact counter evidence for its balances.

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error as MongoError,
    ClientSession, Collection,
};

use crate::budget::{BudgetError, PlatformPeriodLedger};
use crate::budget_counters::{self as counters, Counter, LAYOUT};
use crate::budget_period_storage_rules::{
    budget_period_batch_root, budget_period_batch_tail, budget_period_counter_totals,
    budget_period_encoded_root_balances, budget_period_layout, budget_period_root_identity,
    BudgetPeriodBatchRoot, BudgetPeriodLayoutField, BudgetPeriodShardBalance,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodState {
    pub ledger: PlatformPeriodLedger,
    pub counters: Option<Vec<Counter>>,
}

pub enum PeriodStorageError<E> {
    Driver(MongoError),
    Decode(E),
    Unavailable,
}

impl From<PlatformPeriodLedger> for PeriodState {
    // formal: no decision — Construct an original root-only snapshot from the supplied ledger.
    fn from(ledger: PlatformPeriodLedger) -> Self {
        Self {
            ledger,
            counters: None,
        }
    }
}

impl PeriodState {
    // formal: core — Encode the proved balances and the existing BSON layout marker under the original period key. | budget_period_storage_rules::budget_period_encoded_root_balances
    pub fn document(
        &self,
        schema_version: i64,
        period_key: impl FnOnce(u64) -> String,
    ) -> Result<Document, BudgetError> {
        let distributed = self.counters.is_some();
        let mut ledger = self.ledger.clone();
        (ledger.spent, ledger.reserved) =
            budget_period_encoded_root_balances(distributed, ledger.spent, ledger.reserved);
        let mut record =
            mongodb::bson::serialize_to_document(&ledger).map_err(|_| BudgetError::Unavailable)?;
        if distributed {
            record.insert("counter_layout", LAYOUT);
        }
        Ok(doc! {"_id": period_key(ledger.period_start),
        "document_schema_version": schema_version, "record": record})
    }

    // formal: core — Project the actual BSON layout and key before accepting the decoded root. | budget_period_storage_rules::budget_period_root_identity
    pub fn root<E>(
        document: &Document,
        period_key: &impl Fn(u64) -> String,
        decode: impl FnOnce(&Document) -> Result<PlatformPeriodLedger, E>,
    ) -> Result<Self, PeriodStorageError<E>> {
        let mut document = document.clone();
        let record = document
            .get_document_mut("record")
            .map_err(|_| PeriodStorageError::Unavailable)?;
        let field = match record.remove("counter_layout") {
            None => BudgetPeriodLayoutField::Missing,
            Some(Bson::Int32(value)) => BudgetPeriodLayoutField::Int32(value),
            Some(_) => BudgetPeriodLayoutField::Other,
        };
        let distributed = budget_period_layout(field).ok_or(PeriodStorageError::Unavailable)?;
        let ledger = decode(&document).map_err(PeriodStorageError::Decode)?;
        if !budget_period_root_identity(
            &period_key(ledger.period_start),
            document.get_str("_id").ok(),
            distributed,
            ledger.spent,
            ledger.reserved,
        ) {
            return Err(PeriodStorageError::Unavailable);
        }
        Ok(Self {
            ledger,
            counters: distributed.then(Vec::new),
        })
    }

    // formal: core — Validate all actual decoded shards and both signed totals before returning accounting evidence. | budget_period_storage_rules::budget_period_counter_totals
    fn sum<E>(
        &mut self,
        documents: Vec<Document>,
        mut decode_counter: impl FnMut(&Document, u64) -> Result<Counter, E>,
    ) -> Result<(), PeriodStorageError<E>> {
        let mut counters = documents
            .iter()
            .map(|document| decode_counter(document, self.ledger.period_start))
            .collect::<Result<Vec<_>, _>>()
            .map_err(PeriodStorageError::Decode)?;
        counters.sort_by_key(|counter| counter.shard);
        let balances: Vec<_> = counters
            .iter()
            .map(|counter| BudgetPeriodShardBalance {
                shard: counter.shard,
                spent: counter.spent,
                reserved: counter.reserved,
            })
            .collect();
        let (spent, reserved) =
            budget_period_counter_totals(&balances).ok_or(PeriodStorageError::Unavailable)?;
        self.ledger.spent = spent;
        self.ledger.reserved = reserved;
        self.counters = Some(counters);
        Ok(())
    }
}

/// Root-only decoding supplies persisted stop authority without loading counter amounts.
// formal: core — Read and validate only the actual root returned by the bounded MongoDB read. | budget_period_storage_rules::budget_period_root_identity
pub async fn read_root<E>(
    rows: &Collection<Document>,
    start: u64,
    session: &mut ClientSession,
    period_key: impl Fn(u64) -> String,
    find: impl AsyncFnOnce(
        &Collection<Document>,
        Document,
        &mut ClientSession,
        bool,
    ) -> Result<Option<Document>, MongoError>,
    decode: impl FnOnce(&Document) -> Result<PlatformPeriodLedger, E>,
) -> Result<Option<PeriodState>, PeriodStorageError<E>> {
    find(rows, doc! {"_id": period_key(start)}, session, false)
        .await
        .map_err(PeriodStorageError::Driver)?
        .as_ref()
        .map(|document| PeriodState::root(document, &period_key, decode))
        .transpose()
}

// formal: core — Use the retained root layout to load the actual counters in the same MongoDB session. | budget_period_storage_rules::budget_period_counter_totals
pub async fn read<E>(
    rows: &Collection<Document>,
    start: u64,
    session: &mut ClientSession,
    period_key: impl Fn(u64) -> String,
    find: impl AsyncFnOnce(
        &Collection<Document>,
        Document,
        &mut ClientSession,
        bool,
    ) -> Result<Option<Document>, MongoError>,
    decode: impl FnOnce(&Document) -> Result<PlatformPeriodLedger, E>,
    decode_counter: impl FnMut(&Document, u64) -> Result<Counter, E>,
) -> Result<Option<PeriodState>, PeriodStorageError<E>> {
    let Some(mut state) = read_root(rows, start, session, period_key, find, decode).await? else {
        return Ok(None);
    };
    if state.counters.is_some() {
        let mut cursor = rows
            .find(doc! {"_id": {"$in": counters::keys(start)}})
            .session(&mut *session)
            .await
            .map_err(PeriodStorageError::Driver)?;
        let mut documents = Vec::new();
        while let Some(document) = cursor.next(&mut *session).await {
            documents.push(document.map_err(PeriodStorageError::Driver)?);
        }
        state.sum(documents, decode_counter)?;
    }
    Ok(Some(state))
}

// formal: core — Keep the exact counter key set and append the original period root. | budget_counter_rules::budget_counter_key_set
fn batch_keys(start: u64, period_key: &impl Fn(u64) -> String) -> Vec<String> {
    let mut keys = counters::keys(start);
    keys.push(period_key(start));
    keys
}

// formal: core — Select the first actual root key and enforce the decoded layout on the remainder. | budget_period_storage_rules::budget_period_batch_root
fn from_batch<E>(
    start: u64,
    mut documents: Vec<Document>,
    period_key: &impl Fn(u64) -> String,
    decode: impl FnOnce(&Document) -> Result<PlatformPeriodLedger, E>,
    decode_counter: impl FnMut(&Document, u64) -> Result<Counter, E>,
) -> Result<Option<PeriodState>, PeriodStorageError<E>> {
    let key = period_key(start);
    let ids: Vec<_> = documents
        .iter()
        .map(|document| document.get_str("_id").ok())
        .collect();
    let index = match budget_period_batch_root(&ids, &key) {
        BudgetPeriodBatchRoot::Found(index) => index,
        BudgetPeriodBatchRoot::Missing => return Ok(None),
        BudgetPeriodBatchRoot::Corrupt => return Err(PeriodStorageError::Unavailable),
    };
    let mut state = PeriodState::root(&documents.swap_remove(index), period_key, decode)?;
    let has_counters = budget_period_batch_tail(state.counters.is_some(), documents.len())
        .ok_or(PeriodStorageError::Unavailable)?;
    if has_counters {
        state.sum(documents, decode_counter)?;
    }
    Ok(Some(state))
}

// formal: core — Read the original batch in the supplied transaction, then validate its actual root and counter rows. | budget_period_storage_rules::budget_period_batch_root
pub async fn read_batched<E>(
    rows: &Collection<Document>,
    start: u64,
    session: &mut ClientSession,
    period_key: impl Fn(u64) -> String,
    decode: impl FnOnce(&Document) -> Result<PlatformPeriodLedger, E>,
    decode_counter: impl FnMut(&Document, u64) -> Result<Counter, E>,
) -> Result<Option<PeriodState>, PeriodStorageError<E>> {
    let mut cursor = rows
        .find(doc! {"_id": {"$in": batch_keys(start, &period_key)}})
        .session(&mut *session)
        .await
        .map_err(PeriodStorageError::Driver)?;
    let mut documents = Vec::new();
    while let Some(document) = cursor.next(&mut *session).await {
        documents.push(document.map_err(PeriodStorageError::Driver)?);
    }
    from_batch(start, documents, &period_key, decode, decode_counter)
}

// formal: core — Preserve the selected non-session read and validate the actual storage evidence. | budget_period_storage_rules::budget_period_root_identity
pub async fn read_plain<E>(
    rows: &Collection<Document>,
    start: u64,
    batched: bool,
    period_key: impl Fn(u64) -> String,
    decode: impl FnOnce(&Document) -> Result<PlatformPeriodLedger, E>,
    decode_counter: impl FnMut(&Document, u64) -> Result<Counter, E>,
) -> Result<Option<PeriodState>, BudgetError> {
    if batched {
        let documents = rows
            .find(doc! {"_id": {"$in": batch_keys(start, &period_key)}})
            .await
            .map_err(|_| BudgetError::Unavailable)?
            .try_collect::<Vec<_>>()
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        return from_batch(start, documents, &period_key, decode, decode_counter)
            .map_err(|_| BudgetError::Unavailable);
    }
    let Some(document) = rows
        .find_one(doc! {"_id": period_key(start)})
        .await
        .map_err(|_| BudgetError::Unavailable)?
    else {
        return Ok(None);
    };
    let mut state =
        PeriodState::root(&document, &period_key, decode).map_err(|_| BudgetError::Unavailable)?;
    if state.counters.is_some() {
        let documents = rows
            .find(doc! {"_id": {"$in": counters::keys(start)}})
            .await
            .map_err(|_| BudgetError::Unavailable)?
            .try_collect::<Vec<_>>()
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        state
            .sum(documents, decode_counter)
            .map_err(|_| BudgetError::Unavailable)?;
    }
    Ok(Some(state))
}
