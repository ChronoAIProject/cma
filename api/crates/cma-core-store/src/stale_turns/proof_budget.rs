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
    rules::{
        budget_charge, budget_row, point_read, point_row, transfer_plan, BudgetCharge, BudgetRow,
        PointRow, TransferPlan,
    },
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
    // formal: blocked — Start with the whole budget of one MiB. | standard atomics | The shared counter is library state. | stale_turns::a_charge_never_spends_more_than_the_budget
    fn default() -> Self {
        Self {
            remaining: Arc::new(AtomicI64::new(LIMIT)),
        }
    }
}

impl ProofBudget {
    // formal: blocked — Read what the shared budget still has. | standard atomics | The shared counter is library state. | stale_turns::a_charge_never_spends_more_than_the_budget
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

    // formal: core — Return the row itself only up to the smaller of the budget and the row limit. | BSON | MongoDB measures the row before it sends it. | stale_turns::rules::transfer_plan
    pub fn projection(&self, row_cap: i64) -> Document {
        evidence_within(transfer_plan(self.remaining(), row_cap))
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

    // formal: blocked — Run the work with this budget in the scope of its task. | Tokio task scope | The scope belongs to the runtime and ends with the work. | stale_turns::a_writer_scope_returns_the_result_of_its_work
    pub async fn with_writer<F: Future>(&self, work: F) -> F::Output {
        WRITER_BUDGET.scope(self.clone(), work).await
    }
}

// Return a size marker for a record outside the cap. Do not transfer it
// or confuse an oversized record with an absent optional record.
// formal: blocked — Write the size of the row and the size test of the plan into one projection. | BSON | The rule fixed every operand before. | stale_turns::an_oversized_row_empties_the_budget
fn evidence_within(plan: TransferPlan) -> Document {
    doc! {
        "_id": 0,
        "proof_bytes": {(plan.size): plan.row},
        "evidence": {"$cond": [
            {(plan.within): [{(plan.size): plan.row}, plan.cap]}, plan.row, plan.oversized,
        ]},
    }
}

/// Exact writer point reads share the stale-turn limit when publication runs
/// in that scope. A size marker refuses the row before BSON payload transfer.
// formal: core — Charge a returned row exactly when the task has a budget. | MongoDB driver and task scope | Without a budget the row comes back as it is. A missing row stays absent. | stale_turns::rules::point_row
pub async fn find_with_proof_budget(
    collection: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> mongodb::error::Result<Option<Document>> {
    let budget = WRITER_BUDGET.try_with(Clone::clone).ok();
    let remaining = budget.as_ref().map(ProofBudget::remaining);
    let row = point_query(collection, filter, snapshot, remaining)
        .session(session)
        .await?;
    match point_row(budget, row) {
        PointRow::Missing => Ok(None),
        PointRow::Plain(row) => Ok(Some(row)),
        PointRow::Charged(budget, row) => budget
            .take_row(row)
            .map(Some)
            .map_err(mongodb::error::Error::custom),
    }
}

// formal: core — Ask for the snapshot and limit the transfer before the row is sent. | MongoDB driver | Without a budget the whole row is requested. | stale_turns::rules::point_read
fn point_query(
    collection: &Collection<Document>,
    filter: Document,
    snapshot: bool,
    remaining: Option<i64>,
) -> mongodb::action::FindOne<'_, Document> {
    let plan = point_read(snapshot, remaining, LIMIT);
    let mut query = collection.find_one(filter);
    if plan.snapshot {
        query = query.read_concern(ReadConcern::snapshot());
    }
    if let Some(transfer) = plan.transfer {
        query = query.projection(evidence_within(transfer));
    }
    query
}
