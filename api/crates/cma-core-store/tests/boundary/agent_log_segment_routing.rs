use cma_core_store::agent_log_segments::{
    digest,
    reads::{
        routing::{visit_with_reader, RangeReads},
        LogRange,
    },
    Head, Seal, TransactionLogError, MIGRATION, READER,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::Binary;
use std::{ops::RangeInclusive, sync::Mutex};

#[derive(Debug, PartialEq)]
enum Step {
    SourceKeys,
    Seal(i64),
    Predecessor(i64),
    Witness(Vec<u8>),
    Scan(i64, i64, Option<(i64, Vec<u8>)>),
    Visit(u64),
}

struct Reader<'a> {
    steps: &'a Mutex<Vec<Step>>,
    head: &'a Head,
    witness_matches: bool,
    predecessor_matches: bool,
    reported_bytes: i64,
}

impl<'a> Reader<'a> {
    fn new(steps: &'a Mutex<Vec<Step>>, head: &'a Head) -> Self {
        Self {
            steps,
            head,
            witness_matches: false,
            predecessor_matches: true,
            reported_bytes: 90,
        }
    }
}

impl RangeReads for Reader<'_> {
    async fn prove_source_keys(&mut self) -> Result<(), TransactionLogError> {
        self.steps.lock().unwrap().push(Step::SourceKeys);
        Ok(())
    }

    async fn containing_seal(&mut self, position: i64) -> Result<Seal, TransactionLogError> {
        self.steps.lock().unwrap().push(Step::Seal(position));
        assert!((3..=4).contains(&position));
        Ok(Seal {
            id: "seal_fixture".into(),
            format_version: 1,
            agent_id: self.head.agent_id.clone(),
            incarnation: self.head.incarnation.clone(),
            ordinal: 1,
            start_seq: 3,
            end_seq: 4,
            entry_count: 2,
            encoded_bytes: 50,
            previous_seal: None,
            prefix_count: 4,
            prefix_bytes: 100,
            leaf_digests: digest::binary([0x11]),
            seal_digest: digest::binary([0x22]),
            digest_version: digest::VERSION.into(),
            sealing_operation: "seal".into(),
            source_format: "source".into(),
            storage_kind: "storage".into(),
        })
    }

    async fn check_predecessor(&mut self, ordinal: i64) -> Result<(), TransactionLogError> {
        self.steps.lock().unwrap().push(Step::Predecessor(ordinal));
        if !self.predecessor_matches {
            return Err(SandboxStoreError::Corrupt("invalid predecessor".into()).into());
        }
        Ok(())
    }

    fn prefetched_tail_matches(&self, proof: &Binary) -> bool {
        self.steps
            .lock()
            .unwrap()
            .push(Step::Witness(proof.bytes.clone()));
        self.witness_matches
    }

    async fn scan<F>(
        &mut self,
        range: RangeInclusive<i64>,
        proof: Option<(&Binary, i64)>,
        visit: &mut F,
    ) -> Result<i64, TransactionLogError>
    where
        F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send,
    {
        self.steps.lock().unwrap().push(Step::Scan(
            *range.start(),
            *range.end(),
            proof.map(|(binary, start)| (start, binary.bytes.clone())),
        ));
        for position in range {
            visit(AgentLogEntry {
                agent_id: AgentId(self.head.agent_id.clone()),
                seq: position as u64,
                appended_at: "2026-09-05T00:00:00Z".into(),
                kind: AgentLogKind::Deleted,
            })?;
        }
        Ok(self.reported_bytes)
    }
}

fn head() -> Head {
    Head {
        agent_id: "agt_fixture".into(),
        format_version: 1,
        incarnation: "a".repeat(64),
        revision: 4,
        active_ordinal: 2,
        active_start_seq: 5,
        last_seq: 8,
        active_count: 4,
        active_bytes: 90,
        previous_seal: Some(digest::binary([0x22])),
        lifetime_count: 8,
        lifetime_bytes: 190,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 8,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

fn record(
    steps: &Mutex<Vec<Step>>,
) -> impl FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + '_ {
    |entry| {
        steps.lock().unwrap().push(Step::Visit(entry.seq));
        Ok(())
    }
}

#[tokio::test]
async fn routes_from_seals_to_requested_active_rows() {
    let head = head();
    let steps = Mutex::new(Vec::new());
    let mut reader = Reader::new(&steps, &head);
    let proof = digest::binary([0x55]);
    assert!(matches!(
        visit_with_reader(
            &mut reader,
            &head,
            LogRange {
                after: 2,
                through: 9,
                limit: 4
            },
            Some(&proof),
            false,
            record(&steps),
        )
        .await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert!(steps.lock().unwrap().is_empty());
    visit_with_reader(
        &mut reader,
        &head,
        LogRange {
            after: 2,
            through: 8,
            limit: 4,
        },
        Some(&proof),
        false,
        record(&steps),
    )
    .await
    .unwrap();
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [
            Step::SourceKeys,
            Step::Seal(3),
            Step::Scan(3, 4, Some((3, vec![0x11]))),
            Step::Visit(3),
            Step::Visit(4),
            Step::Predecessor(1),
            Step::Scan(5, 6, Some((5, vec![0x55]))),
            Step::Visit(5),
            Step::Visit(6),
        ]
    );
    visit_with_reader(
        &mut reader,
        &head,
        LogRange {
            after: 2,
            through: 3,
            limit: 1,
        },
        Some(&proof),
        true,
        record(&steps),
    )
    .await
    .unwrap();
    assert_eq!(
        *steps.lock().unwrap(),
        [
            Step::Seal(3),
            Step::Scan(3, 3, Some((3, vec![0x11]))),
            Step::Visit(3),
        ]
    );
}

#[tokio::test]
async fn uncertified_pages_charge_the_full_tail_and_only_visit_requested_rows() {
    let head = head();
    let steps = Mutex::new(Vec::new());
    let mut reader = Reader::new(&steps, &head);
    visit_with_reader(
        &mut reader,
        &head,
        LogRange {
            after: 5,
            through: 7,
            limit: 1,
        },
        None,
        true,
        record(&steps),
    )
    .await
    .unwrap();
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [Step::Predecessor(1), Step::Scan(5, 8, None), Step::Visit(6),]
    );
    reader.reported_bytes = 89;
    assert!(matches!(
        visit_with_reader(
            &mut reader,
            &head,
            LogRange {
                after: 5,
                through: 7,
                limit: 1
            },
            None,
            true,
            record(&steps),
        )
        .await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(
        *steps.lock().unwrap(),
        [Step::Predecessor(1), Step::Scan(5, 8, None), Step::Visit(6),]
    );
}

#[tokio::test]
async fn empty_page_checks_predecessor_and_reuses_only_a_valid_tail_witness() {
    let head = head();
    let steps = Mutex::new(Vec::new());
    let mut reader = Reader::new(&steps, &head);
    let proof = digest::binary([0x55]);
    let empty = || LogRange {
        after: 6,
        through: 6,
        limit: 1,
    };
    visit_with_reader(
        &mut reader,
        &head,
        empty(),
        Some(&proof),
        true,
        record(&steps),
    )
    .await
    .unwrap();
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [
            Step::Predecessor(1),
            Step::Witness(vec![0x55]),
            Step::Scan(8, 8, Some((5, vec![0x55]))),
        ]
    );
    reader.witness_matches = true;
    visit_with_reader(
        &mut reader,
        &head,
        empty(),
        Some(&proof),
        true,
        record(&steps),
    )
    .await
    .unwrap();
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [Step::Predecessor(1), Step::Witness(vec![0x55]),]
    );
    reader.predecessor_matches = false;
    assert!(matches!(
        visit_with_reader(&mut reader, &head, empty(), Some(&proof), true, record(&steps)).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message))) if message == "invalid predecessor"
    ));
    assert_eq!(*steps.lock().unwrap(), [Step::Predecessor(1)]);
}

#[tokio::test]
async fn an_empty_active_segment_has_no_source_rows_to_scan() {
    let head = Head {
        active_count: 0,
        active_bytes: 0,
        active_start_seq: 9,
        ..head()
    };
    let steps = Mutex::new(Vec::new());
    let mut reader = Reader::new(&steps, &head);
    let proof = digest::binary([0x55]);
    let empty = || LogRange {
        after: 8,
        through: 8,
        limit: 1,
    };
    visit_with_reader(
        &mut reader,
        &head,
        empty(),
        Some(&proof),
        true,
        record(&steps),
    )
    .await
    .unwrap();
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [Step::Predecessor(1)]
    );
    visit_with_reader(&mut reader, &head, empty(), None, true, record(&steps))
        .await
        .unwrap();
    assert_eq!(*steps.lock().unwrap(), [Step::Predecessor(1)]);
}
