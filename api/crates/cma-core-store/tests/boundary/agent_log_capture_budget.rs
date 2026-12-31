use cma_core_store::agent_log_segments::{
    capture_budget::{segment_bytes_with_reader, SegmentSizes},
    Head, TransactionLogError, MIGRATION, READER,
};
use layer2_core::sandbox::store::SandboxStoreError;

#[derive(Debug, PartialEq)]
enum Read {
    Certificate(u64),
    Latest(i64),
    Full(i64, i64),
}

struct Sizes {
    calls: Vec<Read>,
    certificate: Result<Option<i64>, SandboxStoreError>,
    aggregate: i64,
}

impl SegmentSizes<u64> for Sizes {
    async fn proof_bytes(&mut self, proof: u64) -> Result<Option<i64>, TransactionLogError> {
        self.calls.push(Read::Certificate(proof));
        self.certificate.clone().map_err(Into::into)
    }

    async fn latest_bytes(&mut self, position: i64) -> Result<i64, TransactionLogError> {
        self.calls.push(Read::Latest(position));
        Ok(53)
    }

    async fn active_bytes(&mut self, start: i64, end: i64) -> Result<i64, TransactionLogError> {
        self.calls.push(Read::Full(start, end));
        Ok(self.aggregate)
    }
}

fn head(count: i64) -> Head {
    Head {
        agent_id: "agt_fixture".into(),
        format_version: 1,
        incarnation: "a".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 5,
        last_seq: 8,
        active_count: count,
        active_bytes: 80,
        previous_seal: None,
        lifetime_count: 8,
        lifetime_bytes: 180,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 8,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

#[tokio::test]
async fn active_tail_guard_precedes_the_certificate_point_and_source_reads() {
    let mut reader = Sizes {
        calls: Vec::new(),
        certificate: Err(SandboxStoreError::Corrupt("malformed certificate".into())),
        aggregate: 80,
    };
    assert!(matches!(
        segment_bytes_with_reader(&mut reader, Some(7), &head(0), 40).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    ));
    assert!(reader.calls.is_empty());
    assert!(matches!(
        segment_bytes_with_reader(&mut reader, Some(7), &head(4), 40).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message))) if message == "malformed certificate"
    ));
    assert_eq!(reader.calls, [Read::Certificate(7)]);
}

#[tokio::test]
async fn certificate_precedes_tail_size_and_missing_certificate_uses_the_full_tail() {
    let mut reader = Sizes {
        calls: Vec::new(),
        certificate: Ok(Some(40)),
        aggregate: 80,
    };
    let head = head(4);
    assert_eq!(
        segment_bytes_with_reader(&mut reader, Some(7), &head, 40)
            .await
            .unwrap(),
        53
    );
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [Read::Certificate(7), Read::Latest(8)]
    );

    reader.certificate = Ok(Some(41));
    assert_eq!(
        segment_bytes_with_reader(&mut reader, Some(7), &head, 40)
            .await
            .unwrap(),
        41
    );
    assert_eq!(std::mem::take(&mut reader.calls), [Read::Certificate(7)]);

    reader.certificate = Ok(None);
    assert_eq!(
        segment_bytes_with_reader(&mut reader, Some(7), &head, 40)
            .await
            .unwrap(),
        80
    );
    assert_eq!(std::mem::take(&mut reader.calls), [Read::Certificate(7)]);

    assert_eq!(
        segment_bytes_with_reader(&mut reader, Some(7), &head, 80)
            .await
            .unwrap(),
        80
    );
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [Read::Certificate(7), Read::Full(5, 8)]
    );

    reader.aggregate = 79;
    assert!(matches!(
        segment_bytes_with_reader(&mut reader, None, &head, 80).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(reader.calls, [Read::Full(5, 8)]);
}

#[test]
fn the_certificate_is_sized_at_its_exact_identity() {
    use cma_core_store::agent_log_segments::capture_budget::rules::certificate_point;
    let point = certificate_point("agt_fixture", "inc_fixture", 7, 9);
    assert_eq!(point.identity, ("_id", "agt_fixture"));
    assert_eq!(point.incarnation, ("head.incarnation", "inc_fixture"));
    assert_eq!(point.head_revision, ("head.revision", 7));
    assert_eq!(point.agent_revision, ("agent_revision", 9));
}
