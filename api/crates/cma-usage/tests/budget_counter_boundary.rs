use cma_usage::budget_counter_rules::*;

#[test]
fn intermediate_reserve_and_spend_bounds() {
    let max = i64::MAX as u64;
    let change = BudgetCounterChange {
        retained: 5,
        released: 15,
        debit: 12,
    };
    assert_eq!(budget_counter_balances(change, 0, 10), Some((12, 0)));
    assert_eq!(budget_counter_balances(change, max, 10), None);
    assert_eq!(budget_counter_balances(change, 0, 1), None);
    let intermediate_overflow = BudgetCounterChange {
        retained: max,
        released: max,
        debit: 0,
    };
    assert_eq!(budget_counter_balances(intermediate_overflow, 0, 1), None);
}

#[test]
fn net_changes_use_a_strict_comparison() {
    let change = BudgetCounterChange {
        retained: 3,
        released: 15,
        debit: 12,
    };
    assert!(!budget_counter_increases_total(change));
    assert!(budget_counter_increases_total(BudgetCounterChange {
        released: 14,
        ..change
    }));
    assert!(!budget_counter_increases_total(BudgetCounterChange {
        released: 16,
        ..change
    }));
}

#[test]
fn routing_uses_only_the_existing_new_shards() {
    assert_eq!(budget_counter_partition(0), 1);
    assert_eq!(budget_counter_partition(14), 15);
    assert_eq!(budget_counter_partition(15), 1);
    assert_eq!(budget_counter_partition(255), 1);
    assert!((0..=u8::MAX).all(|byte| (1..16).contains(&budget_counter_partition(byte))));
}

#[test]
fn the_fence_needs_exactly_sixteen_matches() {
    assert!(!budget_counter_fence_matches(15));
    assert!(budget_counter_fence_matches(16));
    assert!(!budget_counter_fence_matches(17));
}

#[test]
fn counter_key_uses_the_existing_decimal_spelling() {
    let mut decimal = vec![b':'];
    append_budget_counter_decimal(120, &mut decimal);
    append_budget_counter_decimal(0, &mut decimal);
    assert_eq!(decimal, b":1200");
    assert_eq!(budget_counter_key_bytes(0, 0), b"platform-counter:0:0");
    assert_eq!(budget_counter_key_bytes(12, 3), b"platform-counter:12:3");
    assert_eq!(
        budget_counter_key_bytes(u64::MAX, u16::MAX),
        b"platform-counter:18446744073709551615:65535"
    );
}

#[test]
fn counter_key_batch_includes_legacy_and_all_new_shards() {
    let keys = budget_counter_key_set(12);
    let expected: Vec<_> = (0..16)
        .map(|shard| format!("platform-counter:12:{shard}").into_bytes())
        .collect();
    assert_eq!(keys, expected);
}

#[test]
fn counter_decode_checks_the_original_key_coordinates_and_signed_fields() {
    let key = Some(&b"platform-counter:12:3"[..]);
    let values = [9, 2, 5];
    assert!(budget_counter_row_admitted(12, 12, 3, key, values));
    assert!(!budget_counter_row_admitted(13, 12, 3, key, values));
    assert!(!budget_counter_row_admitted(12, 12, 16, key, values));
    assert!(!budget_counter_row_admitted(12, 12, 3, None, values));
    assert!(!budget_counter_row_admitted(
        12,
        12,
        3,
        Some(b"platform-counter:12:03"),
        values
    ));
    for index in 0..values.len() {
        let mut oversized = values;
        oversized[index] = i64::MAX as u64 + 1;
        assert!(!budget_counter_row_admitted(12, 12, 3, key, oversized));
    }
}

#[test]
fn counter_write_fences_the_original_revision() {
    let max = i64::MAX as u64;
    assert_eq!(budget_counter_revision(0), Some((0, 1)));
    assert_eq!(budget_counter_revision(max - 1), Some((i64::MAX - 1, max)));
    assert_eq!(budget_counter_revision(max), None);
    assert_eq!(budget_counter_revision(u64::MAX), None);
}

#[cfg(feature = "reporting")]
mod storage {
    use cma_types::SubjectId;
    use cma_usage::budget_counters::{self, Counter, CounterError};
    use mongodb::bson::{doc, Document};
    use mongodb::Client;

    #[test]
    fn retained_counter_codec_uses_the_actual_bson_key_and_owner_digest() {
        let counter = Counter {
            period_start: 0,
            shard: 0,
            spent: 9,
            reserved: 2,
            revision: 5,
        };
        let mut document = counter.document(1).unwrap();
        assert_eq!(
            document,
            doc! {
                "_id": "platform-counter:0:0", "document_schema_version": 1_i64,
                "record": {"period_start": 0_i64, "shard": 0_i32, "spent": 9_i64,
                    "reserved": 2_i64, "revision": 5_i64}
            }
        );
        let decode = |row: &Document| {
            mongodb::bson::deserialize_from_bson(row.get("record").unwrap().clone())
        };
        assert!(matches!(Counter::decode(&document, 0, decode), Ok(actual) if actual == counter));
        document.insert("_id", "platform-counter:0:00");
        assert!(matches!(
            Counter::decode(&document, 0, decode),
            Err(CounterError::Unavailable)
        ));
        assert_eq!(
            budget_counters::partition(&SubjectId::new("owner-alpha")),
            4
        );
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn counter_write_and_fence_use_the_original_snapshot_revisions() {
        let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let name = format!("budget_counters_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        let rows = database.collection::<Document>("counters");
        let mut counters: Vec<_> = (0..16)
            .map(|shard| Counter {
                period_start: 120,
                shard,
                spent: 9,
                reserved: 2,
                revision: 1,
            })
            .collect();
        rows.insert_many(counters.iter().map(|counter| counter.document(1).unwrap()))
            .await
            .unwrap();

        let mut changed = counters[3].clone();
        changed.spent = 12;
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let saved = budget_counters::save(&rows, &changed, 1, &mut session).await;
        session.commit_transaction().await.unwrap();
        let actual = rows
            .find_one(doc! {"_id": "platform-counter:120:3"})
            .await
            .unwrap()
            .unwrap();

        session.start_transaction().await.unwrap();
        let stale_replace = budget_counters::save(&rows, &changed, 1, &mut session).await;
        session.abort_transaction().await.unwrap();

        session.start_transaction().await.unwrap();
        let stale_fence = budget_counters::fence(&rows, &counters, &mut session).await;
        session.abort_transaction().await.unwrap();
        let after_abort = rows
            .count_documents(doc! {"platform_transition_fence": {"$exists": true}})
            .await
            .unwrap();

        counters[3] = changed;
        counters[3].revision = 2;
        session.start_transaction().await.unwrap();
        let current_fence = budget_counters::fence(&rows, &counters, &mut session).await;
        session.commit_transaction().await.unwrap();
        let matched = rows
            .count_documents(doc! {"platform_transition_fence": 1_i64})
            .await
            .unwrap();
        database.drop().await.unwrap();

        assert!(saved.is_ok());
        assert_eq!(
            actual
                .get_document("record")
                .unwrap()
                .get_i64("spent")
                .unwrap(),
            12
        );
        assert_eq!(
            actual
                .get_document("record")
                .unwrap()
                .get_i64("revision")
                .unwrap(),
            2
        );
        assert!(matches!(stale_replace, Err(CounterError::Unavailable)));
        assert!(matches!(stale_fence, Ok(false)));
        assert_eq!(after_abort, 0);
        assert!(matches!(current_fence, Ok(true)));
        assert_eq!(matched, 16);
    }
}
