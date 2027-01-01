use std::{sync::Mutex, time::Duration};

use cma_usage::{
    report_schema::{
        prepare_report_schema, report_index_model, seed_report_controls, ReportSchemaPorts,
    },
    report_schema_rules::report_sort_pair,
    sandbox_metrics::{MetricsError, Result},
};
use mongodb::{
    bson::{doc, Document},
    IndexModel,
};

#[derive(Debug)]
enum Call {
    Collections(&'static [&'static str]),
    Index(&'static str, IndexModel),
    Bindings,
    Allocation,
}

#[derive(Default)]
struct Recorder {
    calls: Mutex<Vec<Call>>,
    fail_at_bindings: bool,
}

impl ReportSchemaPorts for Recorder {
    async fn ensure_collections(&self, names: &'static [&'static str]) -> Result<()> {
        self.calls.lock().unwrap().push(Call::Collections(names));
        Ok(())
    }

    async fn register_index(&self, name: &'static str, index: IndexModel) -> Result<()> {
        self.calls.lock().unwrap().push(Call::Index(name, index));
        Ok(())
    }

    async fn prepare_bindings(&self) -> Result<()> {
        self.calls.lock().unwrap().push(Call::Bindings);
        if self.fail_at_bindings {
            Err(MetricsError::Unavailable)
        } else {
            Ok(())
        }
    }

    async fn prepare_allocation_rollups(&self) -> Result<()> {
        self.calls.lock().unwrap().push(Call::Allocation);
        Ok(())
    }
}

#[tokio::test]
async fn reporting_schema_preserves_registration_order_and_stops_on_error() {
    let recorder = Recorder::default();
    prepare_report_schema(&recorder).await.unwrap();
    let calls = recorder.calls.into_inner().unwrap();
    let expected_collections = [
        "sandbox_usage_reports",
        "sandbox_usage_report_rows",
        "sandbox_usage_report_charts",
        "sandbox_usage_report_control",
        "sandbox_metric_bindings",
        "sandbox_metric_rollups",
        "sandbox_usage_rollups",
    ];
    let Call::Collections(collections) = calls[0] else {
        panic!("{calls:?}")
    };
    assert_eq!(collections, expected_collections);
    for (call, expected) in calls[1..8].iter().zip(expected_collections) {
        let Call::Index(collection, index) = call else {
            panic!("{call:?}")
        };
        assert_eq!(*collection, expected);
        assert_eq!(index.keys, doc! { "expires_at": 1 });
        assert_eq!(
            index.options.as_ref().unwrap().expire_after,
            Some(Duration::ZERO)
        );
    }
    assert_eq!(calls.len(), 43);
    assert!(
        matches!(&calls[8], Call::Index("sandbox_usage_reports", model)
        if model.keys == doc! {"query_hash": 1} && model.options.as_ref().unwrap().unique == Some(true))
    );
    assert!(
        matches!(&calls[39], Call::Index("sandbox_usage_report_charts", model)
        if model.keys == doc! {"report_id": 1, "group": 1, "metric": 1, "rank": -1, "series_id": 1})
    );
    assert!(matches!(calls[40], Call::Bindings));
    assert!(
        matches!(&calls[41], Call::Index("sandbox_metric_rollups", model)
        if model.keys == doc! {"sandbox_id": 1, "day": 1, "chunk": 1})
    );
    assert!(matches!(calls[42], Call::Allocation));

    let recorder = Recorder {
        fail_at_bindings: true,
        ..Recorder::default()
    };
    assert!(matches!(
        prepare_report_schema(&recorder).await,
        Err(MetricsError::Unavailable)
    ));
    let calls = recorder.calls.into_inner().unwrap();
    assert_eq!(calls.len(), 41);
    assert!(matches!(calls.last(), Some(Call::Bindings)));
}

#[test]
fn report_indexes_keep_bson_key_order_and_opt_in_ttl() {
    let keys = doc! {"state": 1, "lease_until": 1, "created_at": 1};
    let index = report_index_model(keys, true, false);
    assert_eq!(
        index.keys.keys().map(String::as_str).collect::<Vec<_>>(),
        ["state", "lease_until", "created_at"]
    );
    let options = index.options.unwrap();
    assert_eq!(options.unique, Some(true));
    assert_eq!(options.expire_after, None);
}

#[tokio::test]
async fn report_page_indexes_keep_nulls_and_sandbox_tie_directions() {
    let pair = report_sort_pair("owner");
    assert_eq!(
        (pair.sort, pair.directions, pair.presence_direction),
        ("owner", [1, -1], 1)
    );
    let recorder = Recorder::default();
    prepare_report_schema(&recorder).await.unwrap();
    let calls = recorder.calls.into_inner().unwrap();
    let sorts = [
        "name",
        "owner",
        "status",
        "last_activity_at",
        "cpu_mean_cores",
        "memory_mean_bytes",
        "disk_latest_bytes",
        "allocated_cpu_core_hours",
        "allocated_memory_gib_hours",
        "allocated_disk_gib_hours",
    ];
    for (chunk, name) in calls[15..35].chunks_exact(2).zip(sorts) {
        for (call, direction) in chunk.iter().zip([1, -1]) {
            let Call::Index("sandbox_usage_report_rows", index) = call else {
                panic!("{call:?}")
            };
            let null_key = format!("nulls.{name}");
            let sort_key = format!("sorts.{name}");
            assert_eq!(
                index.keys.keys().map(String::as_str).collect::<Vec<_>>(),
                ["report_id", &null_key, &sort_key, "sandbox_id"]
            );
            assert_eq!(index.keys.get_i32(&null_key).unwrap(), 1);
            assert_eq!(index.keys.get_i32(&sort_key).unwrap(), direction);
            assert_eq!(index.keys.get_i32("sandbox_id").unwrap(), direction);
        }
    }
}

#[tokio::test]
async fn report_controls_seed_only_absent_rows_in_canonical_order() {
    let writes = Mutex::new(Vec::new());
    seed_report_controls(|filter: Document, change, upsert, multi| {
        writes.lock().unwrap().push((filter, change, upsert, multi));
        std::future::ready(Ok(()))
    })
    .await
    .unwrap();
    let writes = writes.into_inner().unwrap();
    let keys = [
        "admission",
        "observer",
        "rollups",
        "replay",
        "diagnostics",
        "report_cleanup",
        "report:0",
        "report:1",
        "vm:0",
        "vm:1",
    ];
    assert_eq!(writes.len(), keys.len());
    for ((filter, change, upsert, multi), key) in writes.into_iter().zip(keys) {
        assert_eq!(filter, doc! {"_id": key});
        assert_eq!(
            change,
            doc! {"$setOnInsert": {
                "document_schema_version": 1_i64, "revision": 0_i64, "lease_until": 0_i64, "holder": "",
            }}
        );
        assert!(upsert && !multi);
    }
}
