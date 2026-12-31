use cma_usage::{
    controlled_report_update::{controlled_report_update, ControlledWrite},
    sandbox_metrics::MetricsError,
};

#[test]
fn pins_batch_boundary_and_fence_order() {
    let steps = controlled_report_update(200, "rollup", "worker", "projection").unwrap();
    assert!(matches!(
        steps,
        [
            ControlledWrite::Apply {
                collection: "projection"
            },
            ControlledWrite::Fence {
                key: "rollup",
                holder: "worker"
            }
        ]
    ));
    assert!(matches!(
        controlled_report_update(201, "rollup", "worker", "projection"),
        Err(MetricsError::Busy)
    ));
}

#[cfg(feature = "reporting")]
#[tokio::test]
async fn rejects_oversized_batches_before_checking_the_circuit() {
    use cma_usage::{transaction_scope::Policy, ReportingStore};
    use mongodb::{bson::Document, options::ClientOptions, Client};

    let client = Client::with_options(ClientOptions::default()).unwrap();
    let store = ReportingStore::new(
        client.clone(),
        client.database("reporting_boundary"),
        b"fixture",
        Policy {
            open: |_| panic!("the transaction must not open"),
            commit: |_| panic!("the transaction must not commit"),
            abort: |_| panic!("the transaction must not abort"),
            backoff: |_| panic!("the transaction must not start"),
        },
    );
    let denied = store
        .controlled_updates_with_circuit(
            "rollup",
            "worker",
            "projection",
            vec![Document::new(); 201],
            || panic!("an oversized batch must not check the circuit"),
        )
        .await;
    assert!(matches!(denied, Err(MetricsError::Busy)));

    let blocked = store
        .controlled_updates_with_circuit(
            "rollup",
            "worker",
            "projection",
            vec![Document::new(); 200],
            || Err(MetricsError::Unavailable),
        )
        .await;
    assert!(matches!(blocked, Err(MetricsError::Unavailable)));
}

#[test]
fn rollup_batch_boundaries() {
    use cma_usage::controlled_report_update::next_rollup_batch;

    let mut offset = 0;
    assert_eq!(next_rollup_batch(0, &mut offset), None);
    assert_eq!(offset, 0);
    assert_eq!(next_rollup_batch(201, &mut offset), Some((0, 200)));
    assert_eq!(offset, 200);
    assert_eq!(next_rollup_batch(201, &mut offset), Some((200, 201)));
    assert_eq!(offset, 201);
    assert_eq!(next_rollup_batch(201, &mut offset), None);
    assert_eq!(offset, 201);

    let mut beyond = usize::MAX - 1;
    assert_eq!(next_rollup_batch(0, &mut beyond), None);
    assert_eq!(beyond, usize::MAX - 1);
    assert_eq!(next_rollup_batch(usize::MAX, &mut beyond), Some((usize::MAX - 1, usize::MAX)));
    assert_eq!(beyond, usize::MAX);
}
