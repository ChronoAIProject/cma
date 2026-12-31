use cma_usage::usage_delivery_reconciliation::{
    inspect_cursor_digests, retry_seconds, CursorInspectionError,
};

#[tokio::test]
async fn cursor_reads_both_heads_in_order_and_stops_on_the_first_mismatch() {
    let mut reads = Vec::new();
    let result = inspect_cursor_digests(9, 5, Some("head"), Some("validated"), |sequence| {
        reads.push(sequence);
        std::future::ready(Ok(Some(
            if sequence == 9 { "head" } else { "validated" }.into(),
        )))
    })
    .await;
    assert_eq!(result, Ok(()));
    assert_eq!(reads, [9, 5]);

    reads.clear();
    let result = inspect_cursor_digests(9, 5, Some("head"), Some("validated"), |sequence| {
        reads.push(sequence);
        std::future::ready(Ok(None))
    })
    .await;
    assert_eq!(result, Err(CursorInspectionError::Conflict));
    assert_eq!(reads, [9]);

    reads.clear();
    let result = inspect_cursor_digests(0, 0, None, None, |sequence| {
        reads.push(sequence);
        std::future::ready(Err(CursorInspectionError::Unavailable))
    })
    .await;
    assert_eq!(result, Ok(()));
    assert!(reads.is_empty());
}

#[test]
fn retry_delay_preserves_generation_jitter_and_server_bounds() {
    assert_eq!(retry_seconds(i64::MIN, None, 4), 1284);
    assert_eq!(retry_seconds(1, None, 7), 7);
    assert_eq!(retry_seconds(8, Some(800), 1), 800);
    assert_eq!(retry_seconds(9, None, 5), 1280);
    assert_eq!(retry_seconds(i64::MAX, Some(u64::MAX), 0), 3600);
}
