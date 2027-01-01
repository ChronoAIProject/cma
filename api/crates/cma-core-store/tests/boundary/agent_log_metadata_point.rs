use cma_core_store::agent_log_segments::{
    reads::metadata::point::{read_metadata_point, MetadataReader},
    TransactionLogError,
};
use mongodb::bson::{doc, Document};

#[derive(Debug, PartialEq)]
enum Call {
    Budgeted(u32, Document, Option<Document>),
    Standard(Document, bool),
    WithOptions(Document, Option<Document>, Option<Document>, bool),
}

#[derive(Default)]
struct RecordingReader {
    calls: Vec<Call>,
}

impl MetadataReader for RecordingReader {
    type Budget = u32;

    async fn budgeted(
        &mut self,
        budget: &mut u32,
        filter: Document,
        sort: Option<Document>,
    ) -> Result<Option<Document>, TransactionLogError> {
        self.calls.push(Call::Budgeted(*budget, filter, sort));
        *budget -= 1;
        Ok(Some(doc! {"_id": "budgeted"}))
    }

    async fn standard(
        &mut self,
        filter: Document,
        snapshot: bool,
    ) -> Result<Option<Document>, TransactionLogError> {
        self.calls.push(Call::Standard(filter, snapshot));
        Ok(None)
    }

    async fn with_options(
        &mut self,
        filter: Document,
        projection: Option<Document>,
        sort: Option<Document>,
        snapshot: bool,
    ) -> Result<Option<Document>, TransactionLogError> {
        self.calls
            .push(Call::WithOptions(filter, projection, sort, snapshot));
        Ok(Some(doc! {"_id": "selected"}))
    }
}

#[tokio::test]
async fn metadata_point_keeps_sort_projection_budget_and_snapshot() {
    let mut reader = RecordingReader::default();
    let filter = doc! {"agent_id": "agt_fixture", "ordinal": {"$gte": 4_i64}};
    let projection = doc! {"_id": 1};
    let sort = doc! {"ordinal": -1};
    let mut budget = 7;
    assert_eq!(
        read_metadata_point(
            &mut reader,
            filter.clone(),
            Some(projection.clone()),
            Some(sort.clone()),
            true,
            Some(&mut budget),
        )
        .await
        .unwrap(),
        Some(doc! {"_id": "budgeted"}),
    );
    assert_eq!(budget, 6);
    assert_eq!(
        read_metadata_point(&mut reader, filter.clone(), None, None, true, None)
            .await
            .unwrap(),
        None,
    );
    assert_eq!(
        read_metadata_point(
            &mut reader,
            filter.clone(),
            Some(projection.clone()),
            None,
            false,
            None
        )
        .await
        .unwrap(),
        Some(doc! {"_id": "selected"}),
    );
    assert_eq!(
        read_metadata_point(
            &mut reader,
            filter.clone(),
            None,
            Some(sort.clone()),
            true,
            None
        )
        .await
        .unwrap(),
        Some(doc! {"_id": "selected"}),
    );
    assert_eq!(
        reader.calls,
        [
            Call::Budgeted(7, filter.clone(), Some(sort.clone())),
            Call::Standard(filter.clone(), true),
            Call::WithOptions(filter.clone(), Some(projection), None, false),
            Call::WithOptions(filter, None, Some(sort), true),
        ]
    );
}

#[test]
fn point_options_ask_for_a_snapshot_only_with_one() {
    use cma_core_store::agent_log_segments::reads::metadata::point::rules::point_options;
    use mongodb::options::ReadConcern;
    let snapshot = point_options(Some(1), None, true);
    assert_eq!((snapshot.projection, snapshot.sort), (Some(1), None));
    assert_eq!(
        snapshot.concern.map(ReadConcern::custom),
        Some(ReadConcern::snapshot())
    );
    let current = point_options(None, Some(2), false);
    assert_eq!((current.projection, current.sort), (None, Some(2)));
    assert_eq!(current.concern, None);
}
