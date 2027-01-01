use super::{find_with_proof_budget, PreviewBudget, ReadPort, TransactionLogError};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use std::{future::Future, marker::PhantomData};

pub mod rules;
use rules::{filter_fields, read_path, PointLookup, ReadPath};

pub trait PointReader {
    type Budget;

    fn budgeted(
        &mut self,
        budget: &mut Self::Budget,
        filter: Document,
    ) -> impl Future<Output = Result<Option<Document>, TransactionLogError>> + Send;

    fn measured_point(
        &mut self,
        filter: Document,
        snapshot: bool,
    ) -> impl Future<Output = Result<Option<Document>, TransactionLogError>> + Send;
}

// formal: core — Issue the original single read on the selected path. | BSON and async read port | Read through the preview budget when there is one, otherwise as one measured point. | agent_log_segments::projection::point::rules::read_path
pub async fn read_point<R: PointReader>(
    reader: &mut R,
    lookup: PointLookup<'_>,
    budget: Option<&mut R::Budget>,
    snapshot: bool,
) -> Result<Option<Document>, TransactionLogError> {
    let filter = point_filter(lookup);
    match read_path(budget, snapshot) {
        ReadPath::Budgeted { budget } => reader.budgeted(budget, filter).await,
        ReadPath::Point { snapshot } => reader.measured_point(filter, snapshot).await,
    }
}

// formal: core — Encode the exact ordered fields of one point. | BSON | Insert each planned field and value in order. | agent_log_segments::projection::point::rules::filter_fields
fn point_filter(lookup: PointLookup<'_>) -> Document {
    let mut filter = doc! {};
    for item in filter_fields(lookup) {
        filter.insert(item.field, item.value);
    }
    filter
}

pub(super) struct MongoPoint<'a, P> {
    pub(super) collection: &'a Collection<Document>,
    pub(super) session: &'a mut ClientSession,
    pub(super) port: PhantomData<P>,
}

impl<P: ReadPort> PointReader for MongoPoint<'_, P> {
    type Budget = PreviewBudget<P>;

    // formal: core — Read one document through the caller's preview budget and session. | agent_log_segments::preview_budget::rules::query_plan
    async fn budgeted(
        &mut self,
        budget: &mut Self::Budget,
        filter: Document,
    ) -> Result<Option<Document>, TransactionLogError> {
        budget
            .document(self.collection, filter, None, self.session)
            .await
    }

    // formal: blocked — Measure the original point query on the caller session. | MongoDB driver and the measurement of the caller | No choice here. Decided by stale_turns::rules::point_read and stale_turns::rules::point_row. | stale_turns::a_point_read_is_limited_and_charged_only_inside_a_budget
    async fn measured_point(
        &mut self,
        filter: Document,
        snapshot: bool,
    ) -> Result<Option<Document>, TransactionLogError> {
        let query = find_with_proof_budget(self.collection, filter, self.session, snapshot);
        P::measure_segmented_point(query)
            .await
            .map_err(TransactionLogError::Driver)
    }
}
