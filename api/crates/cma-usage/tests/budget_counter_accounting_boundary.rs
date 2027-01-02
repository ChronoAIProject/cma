use cma_usage::budget_counter_accounting_rules::*;

#[test]
fn conversion_requires_enabled_and_no_existing_counters() {
    assert!(budget_counter_should_convert::<u8>(true, None));
    assert!(!budget_counter_should_convert::<u8>(false, None));
    assert!(!budget_counter_should_convert(true, Some(7u8)));
}

#[test]
fn legacy_amounts_remain_in_shard_zero() {
    assert_eq!(budget_counter_seed_balances(17, 23, 0), (17, 23));
    assert_eq!(budget_counter_seed_balances(17, 23, 1), (0, 0));
    assert_eq!(budget_counter_seed_balances(17, 23, 15), (0, 0));
}

#[test]
fn conversion_seeds_all_sixteen_original_partition_rows() {
    let rows = budget_counter_seed_rows(120, 17, 23);
    assert_eq!(rows.len(), 16);
    for (shard, row) in rows.iter().enumerate() {
        assert_eq!(
            (row.period_start, row.shard, row.revision),
            (120, shard as u16, 0)
        );
        assert_eq!(
            (row.spent, row.reserved),
            if shard == 0 { (17, 23) } else { (0, 0) }
        );
    }
}

#[test]
fn routine_partition_reservations_do_not_write_root() {
    assert!(budget_counter_reservation_writes_root(None, false));
    assert!(!budget_counter_reservation_writes_root(Some(15), false));
    assert!(budget_counter_reservation_writes_root(Some(15), true));
}

#[test]
fn mirror_routes_the_actual_period_and_shard() {
    assert!(matches!(
        budget_counter_mirror_plan(None, None),
        BudgetCounterMirror::Ignore
    ));
    assert!(matches!(
        budget_counter_mirror_plan(None, Some(13)),
        BudgetCounterMirror::RejectUnboundShard
    ));
    assert!(matches!(
        budget_counter_mirror_plan(Some(170), None),
        BudgetCounterMirror::Period(170)
    ));
    assert!(matches!(
        budget_counter_mirror_plan(Some(321), Some(13)),
        BudgetCounterMirror::Shard(321, 13)
    ));
}

#[test]
fn settlement_uses_the_original_partition() {
    let rows = [7, 9, 10];
    assert!(std::ptr::eq(
        budget_counter_selected(Some(&rows), 0).unwrap(),
        &rows[0]
    ));
    assert!(std::ptr::eq(
        budget_counter_selected(Some(&rows), 2).unwrap(),
        &rows[2]
    ));
    assert!(budget_counter_selected::<u64>(None, 0).is_none());
}

#[cfg(feature = "reporting")]
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn counter_conversion_and_root_update_share_the_commit_or_abort() {
    use cma_usage::budget::{BudgetError, PlatformPeriodLedger};
    use cma_usage::budget_counter_accounting::{activate, CounterConversion};
    use cma_usage::budget_counters::Counter;
    use mongodb::bson::{doc, Document};
    use mongodb::{Client, ClientSession};

    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("budget_counter_convert_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let rows = database.collection::<Document>("budget");
    rows.insert_one(doc! {"_id": "root", "revision": 2_i64})
        .await
        .unwrap();
    let original = PlatformPeriodLedger {
        period_start: 120,
        period_end: 180,
        settings_revision: 4,
        spent: 17,
        reserved: 23,
        adjustments: 0,
        cloud: None,
        closures: Vec::new(),
        evaluated_at: 120,
        revision: 2,
    };
    let mut session = client.start_session().await.unwrap();

    for commit in [false, true] {
        let mut ledger = original.clone();
        let mut counters = None;
        session.start_transaction().await.unwrap();
        let result = activate(
            CounterConversion {
                rows: &rows,
                enabled: true,
                schema_version: 1,
                ledger: &mut ledger,
                counters: &mut counters,
            },
            &mut session,
            async |ledger: &PlatformPeriodLedger,
                   counters: &[Counter],
                   session: &mut ClientSession| {
                assert_eq!(ledger, &original);
                assert_eq!(counters.len(), 16);
                assert_eq!((counters[0].spent, counters[0].reserved), (17, 23));
                let matched = rows
                    .update_one(
                        doc! {"_id": "root", "revision": ledger.revision as i64},
                        doc! {"$inc": {"revision": 1_i64}, "$set": {"counter_layout": 1_i32}},
                    )
                    .session(session)
                    .await
                    .map_err(|_| BudgetError::Unavailable)?
                    .matched_count;
                assert_eq!(matched, 1);
                Ok(())
            },
            |error| error,
            |_| BudgetError::Unavailable,
        )
        .await;
        assert_eq!(result, Ok(()));
        assert_eq!(ledger.revision, 3);
        assert_eq!(counters.unwrap().len(), 16);
        if commit {
            session.commit_transaction().await.unwrap();
        } else {
            session.abort_transaction().await.unwrap();
        }
        let count = rows
            .count_documents(doc! {"_id": {"$ne": "root"}})
            .await
            .unwrap();
        let root = rows.find_one(doc! {"_id": "root"}).await.unwrap().unwrap();
        assert_eq!(count, if commit { 16 } else { 0 });
        assert_eq!(
            root.get_i64("revision").unwrap(),
            if commit { 3 } else { 2 }
        );
        assert_eq!(root.contains_key("counter_layout"), commit);
    }

    let zero = rows
        .find_one(doc! {"_id": "platform-counter:120:0"})
        .await
        .unwrap()
        .unwrap();
    let last = rows
        .find_one(doc! {"_id": "platform-counter:120:15"})
        .await
        .unwrap()
        .unwrap();
    database.drop().await.unwrap();
    assert_eq!(
        zero.get_document("record").unwrap(),
        &doc! {
            "period_start": 120_i64, "shard": 0_i32, "spent": 17_i64, "reserved": 23_i64, "revision": 0_i64
        }
    );
    assert_eq!(
        last.get_document("record").unwrap(),
        &doc! {
            "period_start": 120_i64, "shard": 15_i32, "spent": 0_i64, "reserved": 0_i64, "revision": 0_i64
        }
    );
}
