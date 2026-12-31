use cma_core_store::agent_log_segments::{
    digest,
    reads::metadata::{containing_with, validate_seal_metadata_row, SealReader},
    Head, Seal, TransactionLogError, MIGRATION, READER,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, doc, Document};

fn seal(ordinal: i64, previous: Option<&Seal>) -> Seal {
    let incarnation = "a".repeat(64);
    let position = ordinal + 1;
    let mut value = Seal {
        id: format!("agt_fixture:{incarnation}:{ordinal:020}"),
        format_version: 1,
        agent_id: "agt_fixture".into(),
        incarnation,
        ordinal,
        start_seq: position,
        end_seq: position,
        entry_count: 1,
        encoded_bytes: 12,
        previous_seal: previous.map(|previous| previous.seal_digest.clone()),
        prefix_count: position,
        prefix_bytes: position * 12,
        leaf_digests: digest::binary(vec![0x12; 32]),
        seal_digest: digest::binary(Vec::new()),
        digest_version: "sha256_raw_bson_v1".into(),
        sealing_operation: "seal-fixture".into(),
        source_format: "legacy_v1".into(),
        storage_kind: "mongo".into(),
    };
    value.seal_digest = value.digest();
    value
}

fn head(active_ordinal: i64, previous: &Seal) -> Head {
    Head {
        agent_id: "agt_fixture".into(),
        format_version: 1,
        incarnation: "a".repeat(64),
        revision: 4,
        active_ordinal,
        active_start_seq: active_ordinal + 1,
        last_seq: active_ordinal + 1,
        active_count: 1,
        active_bytes: 12,
        previous_seal: Some(previous.seal_digest.clone()),
        lifetime_count: active_ordinal + 1,
        lifetime_bytes: (active_ordinal + 1) * 12,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: active_ordinal + 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

#[test]
fn seal_points_require_the_exact_decoded_address() {
    let original = seal(0, None);
    let mut captured = head(1, &original);
    let row = bson::serialize_to_document(&original).unwrap();
    assert_eq!(
        validate_seal_metadata_row(&captured, 0, row.clone()).unwrap(),
        original
    );
    assert!(matches!(
        validate_seal_metadata_row(&captured, 1, row.clone()),
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    captured.incarnation = "b".repeat(64);
    assert!(matches!(
        validate_seal_metadata_row(&captured, 0, row),
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
}

#[derive(Debug, PartialEq)]
enum Call {
    Candidate(Document, Document),
    At(i64),
}

struct RecordingSeals {
    selected: Document,
    points: Vec<Seal>,
    calls: Vec<Call>,
}

impl SealReader for RecordingSeals {
    async fn candidate(
        &mut self,
        filter: Document,
        sort: Document,
    ) -> Result<Option<Document>, TransactionLogError> {
        self.calls.push(Call::Candidate(filter, sort));
        Ok(Some(self.selected.clone()))
    }

    async fn at(&mut self, head: &Head, ordinal: i64) -> Result<Seal, TransactionLogError> {
        self.calls.push(Call::At(ordinal));
        let row = bson::serialize_to_document(&self.points.remove(0)).unwrap();
        validate_seal_metadata_row(head, ordinal, row)
    }
}

#[tokio::test]
async fn containing_seal_checks_predecessor_before_successor() {
    let first = seal(0, None);
    let selected = seal(1, Some(&first));
    let next = seal(2, Some(&selected));
    let captured = head(3, &next);
    let mut reader = RecordingSeals {
        selected: bson::serialize_to_document(&selected).unwrap(),
        points: vec![first.clone(), next],
        calls: Vec::new(),
    };
    let filter = doc! {"agent_id": "agt_fixture", "incarnation": "a".repeat(64), "start_seq": {"$lte": 2_i64}};
    let sort = doc! {"start_seq": -1};
    assert_eq!(
        containing_with(&mut reader, &captured, 2).await.unwrap(),
        selected
    );
    assert_eq!(
        reader.calls,
        [
            Call::Candidate(filter.clone(), sort.clone()),
            Call::At(0),
            Call::At(2)
        ]
    );

    let mut adjacent = RecordingSeals {
        selected: reader.selected.clone(),
        points: vec![first.clone()],
        calls: Vec::new(),
    };
    assert_eq!(
        containing_with(&mut adjacent, &head(2, &selected), 2)
            .await
            .unwrap(),
        selected
    );
    assert_eq!(
        adjacent.calls,
        [Call::Candidate(filter.clone(), sort.clone()), Call::At(0)]
    );

    let mut broken_previous = first;
    broken_previous.sealing_operation = "different".into();
    broken_previous.seal_digest = broken_previous.digest();
    let mut broken = RecordingSeals {
        selected: reader.selected,
        points: vec![broken_previous],
        calls: Vec::new(),
    };
    assert!(matches!(
        containing_with(&mut broken, &captured, 2).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(broken.calls, [Call::Candidate(filter, sort), Call::At(0)]);
}
