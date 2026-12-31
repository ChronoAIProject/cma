use std::{
    future::Future,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
};

use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection,
};

use super::{
    rules::{budget_charge, budget_row, budget_transfer_cap, BudgetCharge, BudgetRow},
    ScanError,
};

const LIMIT: i64 = 1024 * 1024;

tokio::task_local! {
    static WRITER_BUDGET: ProofBudget;
}

#[derive(Clone)]
pub struct ProofBudget {
    remaining: Arc<AtomicI64>,
}

impl Default for ProofBudget {
    // formal: no decision — Start with the whole budget of one MiB.
    fn default() -> Self {
        Self {
            remaining: Arc::new(AtomicI64::new(LIMIT)),
        }
    }
}

impl ProofBudget {
    // formal: no decision — Read what the shared budget still has.
    pub fn remaining(&self) -> i64 {
        self.remaining.load(Ordering::Relaxed)
    }

    // formal: core — Charge one size to the budget that all readers share. | standard atomics | The atomic update repeats the rule on the current value, so two charges never spend the same bytes. | stale_turns::rules::budget_charge
    pub fn charge(&self, bytes: i64) -> Result<(), ScanError> {
        let previous = self
            .remaining
            .fetch_update(
                Ordering::Relaxed,
                Ordering::Relaxed,
                |remaining| match budget_charge(remaining, bytes) {
                    BudgetCharge::Invalid => None,
                    BudgetCharge::Covered { left } | BudgetCharge::Exhausted { left } => Some(left),
                },
            )
            .unwrap_or_else(|remaining| remaining);
        match budget_charge(previous, bytes) {
            BudgetCharge::Invalid => Err(ScanError::Invalid),
            BudgetCharge::Covered { .. } => Ok(()),
            BudgetCharge::Exhausted { .. } => Err(ScanError::ProofBudget),
        }
    }

    // formal: core — Charge the size that MongoDB measured for the whole row. | BSON | A row without that size is invalid. | stale_turns::rules::budget_charge
    pub fn charge_row(&self, row: &Document) -> Result<(), ScanError> {
        self.charge(i64::from(
            row.get_i32("proof_bytes").map_err(|_| ScanError::Invalid)?,
        ))
    }

    // Return a size marker for a record outside the cap. Do not transfer it
    // or confuse an oversized record with an absent optional record.
    // formal: core — Return the row itself only up to the smaller of the budget and the row limit. | BSON and the MongoDB size operator | The measured size always comes back. | stale_turns::rules::budget_transfer_cap
    pub fn projection(&self, row_cap: i64) -> Document {
        doc! {
            "_id": 0,
            "proof_bytes": {"$bsonSize": "$$ROOT"},
            "evidence": {"$cond": [
                {"$lte": [{"$bsonSize": "$$ROOT"}, budget_transfer_cap(self.remaining(), row_cap)]},
                "$$ROOT", "$$REMOVE",
            ]},
        }
    }

    // formal: core — Charge a row before its evidence is used. A row without evidence empties the budget. | BSON and standard atomics | The measured size is charged first. | stale_turns::rules::budget_row
    pub fn take_row(&self, row: Document) -> Result<Document, ScanError> {
        self.charge_row(&row)?;
        match budget_row(row.get_document("evidence").ok().cloned()) {
            BudgetRow::Evidence(evidence) => Ok(evidence),
            BudgetRow::Oversized { left } => {
                self.remaining.store(left, Ordering::Relaxed);
                Err(ScanError::ProofBudget)
            }
        }
    }

    // formal: no decision — Run the work with this budget in the scope of its task.
    pub async fn with_writer<F: Future>(&self, work: F) -> F::Output {
        WRITER_BUDGET.scope(self.clone(), work).await
    }
}

/// Exact writer point reads share the stale-turn limit when publication runs
/// in that scope. A size marker refuses the row before BSON payload transfer.
// formal: core — Read one point in the caller's session and charge it when the task has a budget. | MongoDB driver and task scope | Without a budget the row is returned as it is. A snapshot read asks for the snapshot concern. | stale_turns::rules::budget_row
pub async fn find_with_proof_budget(
    collection: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> mongodb::error::Result<Option<Document>> {
    let budget = WRITER_BUDGET.try_with(Clone::clone).ok();
    let mut query = collection.find_one(filter);
    if snapshot {
        query = query.read_concern(ReadConcern::snapshot());
    }
    if let Some(budget) = &budget {
        query = query.projection(budget.projection(LIMIT));
    }
    let row = query.session(session).await?;
    match (budget, row) {
        (Some(budget), Some(row)) => budget
            .take_row(row)
            .map(Some)
            .map_err(mongodb::error::Error::custom),
        (_, row) => Ok(row),
    }
}
