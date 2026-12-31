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

// formal: core — Issue the original single read with its exact ordered fields. | BSON and async read port | projection::point::filter_fields, projection::point::read_path
pub async fn read_point<R: PointReader>(
    reader: &mut R,
    lookup: PointLookup<'_>,
    budget: Option<&mut R::Budget>,
    snapshot: bool,
) -> Result<Option<Document>, TransactionLogError> {
    let mut filter = doc! {};
    for item in filter_fields(lookup) {
        filter.insert(item.field, item.value);
    }
    match read_path(budget, snapshot) {
        ReadPath::Budgeted { budget } => reader.budgeted(budget, filter).await,
        ReadPath::Point { snapshot } => reader.measured_point(filter, snapshot).await,
    }
}

pub(super) struct MongoPoint<'a, P> {
    pub(super) collection: &'a Collection<Document>,
    pub(super) session: &'a mut ClientSession,
    pub(super) port: PhantomData<P>,
}

impl<P: ReadPort> PointReader for MongoPoint<'_, P> {
    type Budget = PreviewBudget<P>;

    // formal: core — Charge and decode one document using the caller's budget and session. | MongoDB driver | preview_budget::PreviewBudget::document
    async fn budgeted(
        &mut self,
        budget: &mut Self::Budget,
        filter: Document,
    ) -> Result<Option<Document>, TransactionLogError> {
        budget
            .document(self.collection, filter, None, self.session)
            .await
    }

    // formal: core — Measure the original point query on the caller session. | MongoDB driver | stale_turns::proof_budget::find_with_proof_budget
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
