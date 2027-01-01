use cma_core_store::agent_log_segments::{
    projection::point::{read_point, rules::PointLookup, PointReader},
    TransactionLogError,
};
use mongodb::bson::{doc, Document};

#[derive(Debug, PartialEq)]
enum Read {
    Budgeted(u32, Vec<u8>),
    Point(Vec<u8>, bool),
}

#[derive(Default)]
struct RecordingReader {
    calls: Vec<Read>,
    row: Option<Document>,
}

impl PointReader for RecordingReader {
    type Budget = u32;

    async fn budgeted(
        &mut self,
        budget: &mut u32,
        filter: Document,
    ) -> Result<Option<Document>, TransactionLogError> {
        self.calls
            .push(Read::Budgeted(*budget, filter.to_vec().unwrap()));
        *budget -= 1;
        Ok(self.row.take())
    }

    async fn measured_point(
        &mut self,
        filter: Document,
        snapshot: bool,
    ) -> Result<Option<Document>, TransactionLogError> {
        self.calls
            .push(Read::Point(filter.to_vec().unwrap(), snapshot));
        Ok(self.row.take())
    }
}

#[tokio::test]
async fn point_reads_keep_the_original_filter_and_budget_or_snapshot() {
    let original = doc! {"_id": "original"};
    let mut reader = RecordingReader {
        row: Some(original.clone()),
        ..Default::default()
    };
    let mut budget = 7;
    let projection = read_point(
        &mut reader,
        PointLookup::Projection { agent: "agent" },
        Some(&mut budget),
        true,
    )
    .await
    .unwrap();
    assert_eq!(projection, Some(original));
    assert_eq!(budget, 6);

    let requested_evidence = || PointLookup::Evidence {
        agent: "agent",
        incarnation: "inc",
        generation: "generation",
        kind: "turn",
        key: "7",
    };
    let missing = read_point(&mut reader, requested_evidence(), None, true)
        .await
        .unwrap();
    assert_eq!(missing, None);
    let transaction = read_point(&mut reader, requested_evidence(), None, false)
        .await
        .unwrap();
    assert_eq!(transaction, None);
    let evidence_filter = doc! {
        "agent_id": "agent",
        "incarnation": "inc",
        "evidence_generation": "generation",
        "kind": "turn",
        "entity_key": "7",
    }
    .to_vec()
    .unwrap();
    assert_eq!(
        reader.calls,
        [
            Read::Budgeted(7, doc! {"_id": "agent"}.to_vec().unwrap()),
            Read::Point(evidence_filter.clone(), true),
            Read::Point(evidence_filter, false),
        ]
    );
}
