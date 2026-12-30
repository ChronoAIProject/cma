use cma_usage::{
    report_chunk::{chunk_write, prepare_chunk, ChunkChildren},
    sandbox_metrics::MetricsError,
};
use mongodb::bson::{doc, RawDocumentBuf};

#[test]
fn report_chunk_preserves_fence_and_order() {
    let rows = [RawDocumentBuf::try_from(&doc! {"n":1_i32}).unwrap()];
    let charts = [RawDocumentBuf::try_from(&doc! {"label":"x"}).unwrap()];
    assert_eq!(rows[0].as_bytes().len(), 12);
    assert_eq!(charts[0].as_bytes().len(), 18);

    let plan = prepare_chunk(&rows, &charts, 30).unwrap();
    assert_eq!(
        plan.children,
        [Some(ChunkChildren::Rows), Some(ChunkChildren::Charts)]
    );
    let lease = doc! {"_id":"report","generation":4_i64,"lease_holder":"worker",
    "$expr":{"$gt":["$lease_until","$$NOW"]}};
    let (fence, update) = chunk_write(lease.clone(), &plan);
    assert_eq!(
        fence,
        doc! {"$and":[lease, {
            "projection_generation":{"$exists":false},
            "bytes":{"$lte":0_i64},
            "$expr":{"$lte":[{"$add":["$bytes",30_i64]},"$reserved_bytes"]},
        }]}
    );
    assert_eq!(
        update,
        doc! {"$inc":{"bytes":30_i64,"row_count":1_i64,"chart_count":1_i64}}
    );
    assert!(matches!(
        prepare_chunk(&rows, &charts, 29),
        Err(MetricsError::Busy)
    ));

    let chart_only = prepare_chunk(&[], &charts, 30).unwrap();
    assert_eq!(chart_only.remaining_bytes, 12);
    assert_eq!(chart_only.children, [None, Some(ChunkChildren::Charts)]);
    let empty = prepare_chunk(&[], &[], 0).unwrap();
    assert_eq!(empty.children, [None, None]);
    assert!(matches!(
        prepare_chunk(&[], &[], -1),
        Err(MetricsError::Busy)
    ));
}
