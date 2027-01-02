//! Bounded model counters for platform admission and settlement.

use std::convert::Infallible;

use cma_types::SubjectId;
use mongodb::bson::{doc, Document};
use mongodb::error::Error as MongoError;
use mongodb::{ClientSession, Collection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::allocated_project_rules::projection_matched;
use crate::budget::BudgetError;
use crate::budget_counter_rules::{
    budget_counter_balances, budget_counter_fence_matches, budget_counter_increases_total,
    budget_counter_key_bytes, budget_counter_key_set, budget_counter_partition,
    budget_counter_revision, budget_counter_row_admitted, BudgetCounterChange,
};

pub use crate::budget_period_storage_rules::BUDGET_PERIOD_COUNTER_LAYOUT as LAYOUT;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counter {
    pub period_start: u64,
    pub shard: u16,
    pub spent: u64,
    pub reserved: u64,
    pub revision: u64,
}

pub enum CounterError<E = Infallible> {
    Driver(MongoError),
    Decode(E),
    Unavailable,
}

/// Zero holds obligations from before conversion. New reservations use an owner partition.
// formal: core — Select a nonzero shard from the first byte of the actual owner digest. | budget_counter_rules::budget_counter_partition
pub fn partition(owner: &SubjectId) -> u16 {
    budget_counter_partition(Sha256::digest(owner.as_str().as_bytes())[0])
}

// formal: core — Render the proved ASCII key for the actual period and shard. | budget_counter_rules::budget_counter_key_bytes
pub fn key(start: u64, shard: u16) -> String {
    String::from_utf8(budget_counter_key_bytes(start, shard)).expect("counter keys are ASCII")
}

// formal: core — Render every proved counter key in the original shard order. | budget_counter_rules::budget_counter_key_set
pub fn keys(start: u64) -> Vec<String> {
    budget_counter_key_set(start)
        .into_iter()
        .map(|bytes| String::from_utf8(bytes).expect("counter keys are ASCII"))
        .collect()
}

impl Counter {
    // formal: core — Serialize the retained record under the proved key derived from its own period and shard. | budget_counter_rules::budget_counter_key_bytes
    pub fn document(&self, schema_version: i64) -> Result<Document, BudgetError> {
        let record =
            mongodb::bson::serialize_to_bson(self).map_err(|_| BudgetError::Unavailable)?;
        Ok(doc! {"_id": key(self.period_start, self.shard),
        "document_schema_version": schema_version, "record": record})
    }

    // formal: core — Check the actual BSON key and the decoded coordinates, amounts and revision. | budget_counter_rules::budget_counter_row_admitted
    pub fn decode<E>(
        document: &Document,
        start: u64,
        read: impl FnOnce(&Document) -> Result<Self, E>,
    ) -> Result<Self, CounterError<E>> {
        let counter = read(document).map_err(CounterError::Decode)?;
        if !budget_counter_row_admitted(
            start,
            counter.period_start,
            counter.shard,
            document.get_str("_id").ok().map(str::as_bytes),
            [counter.spent, counter.reserved, counter.revision],
        ) {
            return Err(CounterError::Unavailable);
        }
        Ok(counter)
    }
}

// formal: core — Read the exact period and shard within the supplied transaction and validate the retained row. | budget_counter_rules::budget_counter_row_admitted
pub async fn read_one<E>(
    rows: &Collection<Document>,
    start: u64,
    shard: u16,
    session: &mut ClientSession,
    find: impl AsyncFnOnce(
        &Collection<Document>,
        Document,
        &mut ClientSession,
        bool,
    ) -> Result<Option<Document>, MongoError>,
    read: impl FnOnce(&Document) -> Result<Counter, E>,
) -> Result<Counter, CounterError<E>> {
    let document = find(rows, doc! {"_id": key(start, shard)}, session, false)
        .await
        .map_err(CounterError::Driver)?
        .ok_or(CounterError::Unavailable)?;
    Counter::decode(&document, start, read)
}

// formal: core — Compare the original signed revision and replace with the next revision only when one MongoDB row matches. | budget_counter_rules::budget_counter_revision
pub async fn save(
    rows: &Collection<Document>,
    counter: &Counter,
    schema_version: i64,
    session: &mut ClientSession,
) -> Result<(), CounterError> {
    let (expected, revision) =
        budget_counter_revision(counter.revision).ok_or(CounterError::Unavailable)?;
    let mut next = counter.clone();
    next.revision = revision;
    let result = rows
        .replace_one(
            doc! {"_id": key(counter.period_start, counter.shard), "record.revision": expected},
            next.document(schema_version)
                .map_err(|_| CounterError::Unavailable)?,
        )
        .session(session)
        .await
        .map_err(CounterError::Driver)?;
    if !projection_matched(result.matched_count) {
        return Err(CounterError::Unavailable);
    }
    Ok(())
}

/// A closure decision fences every retained counter that contributed to its sum.
// formal: core — Fence the original counter keys and revisions and require exactly the proved MongoDB match count. | budget_counter_rules::budget_counter_fence_matches
pub async fn fence(
    rows: &Collection<Document>,
    counters: &[Counter],
    session: &mut ClientSession,
) -> Result<bool, CounterError> {
    let filters: Vec<_> = counters
        .iter()
        .map(|counter| {
            doc! {"_id": key(counter.period_start, counter.shard),
            "record.revision": counter.revision as i64}
        })
        .collect();
    let result = rows
        .update_many(
            doc! {"$or": filters},
            doc! {"$inc": {"platform_transition_fence": 1_i64}},
        )
        .session(session)
        .await
        .map_err(CounterError::Driver)?;
    Ok(budget_counter_fence_matches(result.matched_count))
}

impl BudgetCounterChange {
    // formal: core — Apply both proved balances together after the calculation accepts the change. | budget_counter_rules::budget_counter_balances
    pub fn apply(self, spent: &mut u64, reserved: &mut u64) -> Result<(), BudgetError> {
        let (next_spent, next_reserved) =
            budget_counter_balances(self, *spent, *reserved).ok_or(BudgetError::Unavailable)?;
        *spent = next_spent;
        *reserved = next_reserved;
        Ok(())
    }

    // formal: core — Use the proved net balance change to determine if spend increased. | budget_counter_rules::budget_counter_increases_total
    pub fn increases_total(self) -> bool {
        budget_counter_increases_total(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget_counter_rules::BudgetCounterChange as Change;

    #[test]
    fn accounting_changes_preserve_balances_on_invalid_arithmetic() {
        for (spent, reserved, change) in [
            (
                0,
                1,
                Change {
                    released: 2,
                    ..Default::default()
                },
            ),
            (
                0,
                1,
                Change {
                    retained: i64::MAX as u64,
                    ..Default::default()
                },
            ),
            (
                i64::MAX as u64,
                1,
                Change {
                    released: 1,
                    debit: 1,
                    ..Default::default()
                },
            ),
        ] {
            let mut actual = (spent, reserved);
            assert_eq!(
                change.apply(&mut actual.0, &mut actual.1),
                Err(BudgetError::Unavailable)
            );
            assert_eq!(actual, (spent, reserved));
        }
        let mut actual = (0, 10);
        Change {
            retained: 5,
            released: 15,
            debit: 12,
        }
        .apply(&mut actual.0, &mut actual.1)
        .unwrap();
        assert_eq!(actual, (12, 0));
        assert!(Change {
            retained: 5,
            released: 15,
            debit: 12
        }
        .increases_total());
        assert!(!Change {
            released: 15,
            debit: 15,
            ..Default::default()
        }
        .increases_total());
    }
}
