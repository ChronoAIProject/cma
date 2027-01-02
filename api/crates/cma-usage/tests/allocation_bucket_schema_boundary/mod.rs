#![cfg(feature = "reporting")]

use cma_usage::{
    allocation_bucket_schema_bootstrap::{
        prepare_allocation_bucket_schema, seed_allocation_bucket_controls,
    },
    allocation_bucket_schema_plan::{allocation_bucket_control_keys, Lane},
    sandbox_metrics::MetricsError,
};
use std::{cell::RefCell, future::ready};

#[test]
fn inspection_and_workers_keep_the_same_order_and_labels() {
    assert_eq!(
        allocation_bucket_control_keys(),
        [
            "allocation-buckets-v1:live",
            "allocation-buckets-v1:backfill"
        ],
    );
    assert_eq!(
        (Lane::Live.key(), Lane::Live.label()),
        ("allocation-buckets-v1:live", "live")
    );
    assert_eq!(
        (Lane::Backfill.key(), Lane::Backfill.label()),
        ("allocation-buckets-v1:backfill", "backfill"),
    );
}

#[tokio::test]
async fn schema_creates_collection_then_unique_index_then_expiry_index() {
    let operations = RefCell::new(Vec::new());
    prepare_allocation_bucket_schema(
        |name| {
            operations.borrow_mut().push((name, None));
            ready(Ok(()))
        },
        |index| {
            operations.borrow_mut().push((
                index.collection,
                Some((index.first, index.second, index.unique, index.ttl)),
            ));
            ready(Ok(()))
        },
    )
    .await
    .unwrap();
    assert_eq!(
        operations.into_inner(),
        [
            ("sandbox_usage_allocation_buckets_v1", None),
            (
                "sandbox_usage_allocation_buckets_v1",
                Some((("sandbox_id", 1), Some(("day", 1)), true, false)),
            ),
            (
                "sandbox_usage_allocation_buckets_v1",
                Some((("expires_at", 1), None, false, true)),
            ),
        ],
    );

    let result = prepare_allocation_bucket_schema(
        |_| ready(Err(MetricsError::Unavailable)),
        |_| -> std::future::Ready<cma_usage::sandbox_metrics::Result<()>> {
            panic!("an index was attempted after the collection failed")
        },
    )
    .await;
    assert!(matches!(result, Err(MetricsError::Unavailable)));
}

#[tokio::test]
async fn seed_leaves_existing_rows_alone_and_starts_both_lease_rows_at_zero() {
    let observed = RefCell::new(Vec::new());
    seed_allocation_bucket_controls(|seed| {
        observed.borrow_mut().push((
            seed.key,
            seed.version,
            seed.generation,
            seed.lease_until_ms,
            seed.next_at_ms,
            seed.holder,
            seed.upsert,
            seed.multi,
        ));
        ready(Ok(()))
    })
    .await
    .unwrap();
    assert_eq!(
        observed.into_inner(),
        [
            ("allocation-buckets-v1:live", 1, 0, 0, 0, "", true, false),
            (
                "allocation-buckets-v1:backfill",
                1,
                0,
                0,
                0,
                "",
                true,
                false
            ),
        ],
    );
}
