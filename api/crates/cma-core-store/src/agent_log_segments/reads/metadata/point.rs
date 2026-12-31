use super::{find_with_proof_budget, PreviewBudget, ReadPort, Result, TransactionLogError};
use mongodb::{bson::Document, options::ReadConcern, ClientSession, Collection};
use std::future::Future;

pub mod rules;
use rules::{metadata_point, MetadataPoint};

pub trait MetadataReader {
    type Budget;

    fn budgeted(
        &mut self,
        budget: &mut Self::Budget,
        filter: Document,
        sort: Option<Document>,
    ) -> impl Future<Output = Result<Option<Document>>> + Send;

    fn standard(
        &mut self,
        filter: Document,
        snapshot: bool,
    ) -> impl Future<Output = Result<Option<Document>>> + Send;

    fn with_options(
        &mut self,
        filter: Document,
        projection: Option<Document>,
        sort: Option<Document>,
        snapshot: bool,
    ) -> impl Future<Output = Result<Option<Document>>> + Send;
}

// formal: core — Deliver the proved point read plan using the original filter. | BSON and async read port | metadata::point::rules::metadata_point
pub async fn read_metadata_point<R: MetadataReader>(
    reader: &mut R,
    filter: Document,
    projection: Option<Document>,
    sort: Option<Document>,
    snapshot: bool,
    budget: Option<&mut R::Budget>,
) -> Result<Option<Document>> {
    match metadata_point(budget, projection, sort, snapshot) {
        MetadataPoint::Budgeted { budget, sort } => reader.budgeted(budget, filter, sort).await,
        MetadataPoint::Standard { snapshot } => reader.standard(filter, snapshot).await,
        MetadataPoint::WithOptions {
            projection,
            sort,
            snapshot,
        } => {
            reader
                .with_options(filter, projection, sort, snapshot)
                .await
        }
    }
}

pub(super) struct MongoMetadataReader<'a, P> {
    pub(super) source: &'a Collection<Document>,
    pub(super) session: &'a mut ClientSession,
    pub(super) port: std::marker::PhantomData<P>,
}

impl<P: ReadPort> MetadataReader for MongoMetadataReader<'_, P> {
    type Budget = PreviewBudget<P>;

    // formal: core — Apply the exact original budget and sort to the caller session. | MongoDB | metadata::point::rules::metadata_point
    async fn budgeted(
        &mut self,
        budget: &mut Self::Budget,
        filter: Document,
        sort: Option<Document>,
    ) -> Result<Option<Document>> {
        budget
            .document(self.source, filter, sort, self.session)
            .await
    }

    // formal: core — Use the original proof-budget query and snapshot. | MongoDB | metadata::point::rules::metadata_point
    async fn standard(&mut self, filter: Document, snapshot: bool) -> Result<Option<Document>> {
        let query = find_with_proof_budget(self.source, filter, self.session, snapshot);
        P::measure_segmented_point(query)
            .await
            .map_err(TransactionLogError::Driver)
    }

    // formal: core — Apply the supplied projection, sort and snapshot to the original query. | MongoDB | metadata::point::rules::metadata_point
    async fn with_options(
        &mut self,
        filter: Document,
        projection: Option<Document>,
        sort: Option<Document>,
        snapshot: bool,
    ) -> Result<Option<Document>> {
        let mut find = self.source.find_one(filter);
        if let Some(projection) = projection {
            find = find.projection(projection);
        }
        if let Some(sort) = sort {
            find = find.sort(sort);
        }
        if snapshot {
            find = find.read_concern(ReadConcern::snapshot());
        }
        P::measure_segmented_point(find.session(&mut *self.session))
            .await
            .map_err(TransactionLogError::Driver)
    }
}
