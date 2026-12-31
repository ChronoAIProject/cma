use cma_usage::budget_period_storage_rules::*;

#[test]
fn counter_layout_requires_the_exact_bson_discriminant() {
    assert_eq!(
        budget_period_layout(BudgetPeriodLayoutField::Missing),
        Some(false)
    );
    assert_eq!(
        budget_period_layout(BudgetPeriodLayoutField::Int32(1)),
        Some(true)
    );
    assert_eq!(
        budget_period_layout(BudgetPeriodLayoutField::Int32(2)),
        None
    );
    assert_eq!(budget_period_layout(BudgetPeriodLayoutField::Other), None);
}

#[test]
fn only_counter_backed_roots_zero_both_balances() {
    assert_eq!(budget_period_encoded_root_balances(false, 11, 7), (11, 7));
    assert_eq!(budget_period_encoded_root_balances(true, 11, 7), (0, 0));
}

#[test]
fn root_decode_checks_actual_identity_and_both_balances() {
    assert!(budget_period_root_identity(
        "root",
        Some("root"),
        false,
        11,
        7
    ));
    assert!(budget_period_root_identity(
        "root",
        Some("root"),
        true,
        0,
        0
    ));
    assert!(!budget_period_root_identity(
        "root",
        Some("root"),
        true,
        11,
        0
    ));
    assert!(!budget_period_root_identity(
        "root",
        Some("root"),
        true,
        0,
        7
    ));
    assert!(!budget_period_root_identity(
        "root",
        Some("other"),
        true,
        0,
        0
    ));
    assert!(!budget_period_root_identity("root", None, true, 0, 0));
}

#[test]
fn the_batch_needs_the_first_exact_root() {
    assert!(matches!(
        budget_period_batch_root(&[None, Some("root"), Some("root")], "root"),
        BudgetPeriodBatchRoot::Found(1)
    ));
    assert!(matches!(
        budget_period_batch_root(&[Some("counter")], "root"),
        BudgetPeriodBatchRoot::Corrupt
    ));
    assert!(matches!(
        budget_period_batch_root(&[], "root"),
        BudgetPeriodBatchRoot::Missing
    ));
}

#[test]
fn only_a_counter_root_can_have_a_counter_tail() {
    assert_eq!(budget_period_batch_tail(false, 0), Some(false));
    assert_eq!(budget_period_batch_tail(false, 1), None);
    assert_eq!(budget_period_batch_tail(true, 0), Some(true));
    assert_eq!(budget_period_batch_tail(true, 16), Some(true));
}

#[test]
fn signed_totals_require_one_row_per_original_shard() {
    let mut rows: Vec<_> = (0..16)
        .map(|shard| BudgetPeriodShardBalance {
            shard,
            spent: u64::from(shard),
            reserved: 1,
        })
        .collect();
    assert_eq!(budget_period_counter_totals(&rows), Some((120, 16)));
    assert_eq!(budget_period_counter_totals(&rows[..15]), None);
    rows[15].shard = 14;
    assert_eq!(budget_period_counter_totals(&rows), None);
    rows[15].shard = 15;
    rows[15].spent = i64::MAX as u64;
    assert_eq!(budget_period_counter_totals(&rows), None);
    rows[15].spent = 15;
    rows[15].reserved = i64::MAX as u64;
    assert_eq!(budget_period_counter_totals(&rows), None);
}

#[cfg(feature = "reporting")]
mod mongo {
    use cma_usage::budget::{BudgetError, PlatformPeriodLedger};
    use cma_usage::budget_counters::Counter;
    use cma_usage::budget_period_storage::{self as storage, PeriodState};
    use mongodb::bson::{doc, Document};
    use mongodb::{Client, ClientSession, Collection};

    fn key(start: u64) -> String {
        format!("period:{start}")
    }

    fn decode<T: serde::de::DeserializeOwned>(row: &Document) -> Result<T, ()> {
        mongodb::bson::deserialize_from_document(
            row.get_document("record").map_err(|_| ())?.clone(),
        )
        .map_err(|_| ())
    }

    fn decode_counter(row: &Document, start: u64) -> Result<Counter, ()> {
        Counter::decode(row, start, decode).map_err(|_| ())
    }

    async fn find(
        rows: &Collection<Document>,
        filter: Document,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<Option<Document>, mongodb::error::Error> {
        assert!(!snapshot);
        rows.find_one(filter).session(session).await
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn period_reads_preserve_counter_evidence_and_refuse_missing_partitions() {
        let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let name = format!("budget_period_storage_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        let rows = database.collection::<Document>("budget");
        let start = 120;
        let expected = PeriodState {
            ledger: PlatformPeriodLedger {
                period_start: start,
                period_end: 180,
                settings_revision: 4,
                spent: 120,
                reserved: 32,
                adjustments: 0,
                cloud: None,
                closures: Vec::new(),
                evaluated_at: 120,
                revision: 3,
            },
            counters: Some(
                (0..16)
                    .map(|shard| Counter {
                        period_start: start,
                        shard,
                        spent: u64::from(shard),
                        reserved: 2,
                        revision: 2,
                    })
                    .collect(),
            ),
        };
        let root_doc = expected.document(1, key).unwrap();
        assert_eq!(
            root_doc
                .get_document("record")
                .unwrap()
                .get_i64("spent")
                .unwrap(),
            0
        );
        assert_eq!(
            root_doc
                .get_document("record")
                .unwrap()
                .get_i64("reserved")
                .unwrap(),
            0
        );
        assert_eq!(
            root_doc
                .get_document("record")
                .unwrap()
                .get_i32("counter_layout")
                .unwrap(),
            1
        );
        rows.insert_one(root_doc).await.unwrap();
        rows.insert_many(
            expected
                .counters
                .as_ref()
                .unwrap()
                .iter()
                .rev()
                .map(|counter| counter.document(1).unwrap()),
        )
        .await
        .unwrap();

        for batched in [false, true] {
            let actual = storage::read_plain(&rows, start, batched, key, decode, decode_counter)
                .await
                .unwrap();
            assert_eq!(actual, Some(expected.clone()));
        }
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let snapshot = storage::read(
            &rows,
            start,
            &mut session,
            key,
            find,
            decode,
            decode_counter,
        )
        .await;
        let batch =
            storage::read_batched(&rows, start, &mut session, key, decode, decode_counter).await;
        let root = storage::read_root(&rows, start, &mut session, key, find, decode).await;
        session.abort_transaction().await.unwrap();

        assert!(matches!(snapshot, Ok(Some(actual)) if actual == expected));
        assert!(matches!(batch, Ok(Some(actual)) if actual == expected));
        assert!(
            matches!(root, Ok(Some(actual)) if actual.ledger.spent == 0 && actual.ledger.reserved == 0 && actual.counters == Some(vec![]))
        );

        rows.delete_one(doc! {"_id": "platform-counter:120:15"})
            .await
            .unwrap();
        let no_shard_plain =
            storage::read_plain(&rows, start, false, key, decode, decode_counter).await;
        let no_shard_batched =
            storage::read_plain(&rows, start, true, key, decode, decode_counter).await;
        rows.delete_one(doc! {"_id": key(start)}).await.unwrap();
        let no_root_plain =
            storage::read_plain(&rows, start, false, key, decode, decode_counter).await;
        let no_root_batched =
            storage::read_plain(&rows, start, true, key, decode, decode_counter).await;
        database.drop().await.unwrap();

        assert_eq!(no_shard_plain, Err(BudgetError::Unavailable));
        assert_eq!(no_shard_batched, Err(BudgetError::Unavailable));
        assert_eq!(no_root_plain, Ok(None));
        assert_eq!(no_root_batched, Err(BudgetError::Unavailable));
    }
}
