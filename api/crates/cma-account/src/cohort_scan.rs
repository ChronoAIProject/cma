//! A single page is read once and then matched against the whole subject cohort.
use crate::cohort_scan_policy::{cohort_scan_query, ScanContinuation};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    options::Hint,
    Database,
};

// formal: blocked — The MongoDB driver executes the checked majority read and collects the cursor. | store::account_erasure::scan_tests::shared_pagination_preserves_mixed_bson_identity_order
pub async fn page(
    db: &Database,
    collection: &str,
    after: Option<&Bson>,
) -> mongodb::error::Result<Vec<Document>> {
    let query = cohort_scan_query(collection, after);
    cma_kit_mongo::majority_collection::<Document>(db, query.collection)
        .find(continuation_filter(query.continuation))
        .sort(doc! {(query.sort.0): query.sort.1})
        .hint(Hint::Name(query.hint.into()))
        .limit(query.limit)
        .await?
        .try_collect()
        .await
}

// formal: core — Carry every field from the checked BSON continuation. | BSON encoder | Preserve the planned operator names and original literal. | cohort_scan_policy::cohort_scan_query
fn continuation_filter(continuation: Option<ScanContinuation<&Bson>>) -> Document {
    // A bare _id range would type-bracket and omit mixed string/ObjectId rows.
    match continuation {
        None => Document::new(),
        Some(cursor) => doc! {
            (cursor.expression): {
                (cursor.comparison): [cursor.field, {(cursor.literal): cursor.after}],
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::oid::ObjectId;

    #[test]
    fn cohort_cursor_bson_keeps_the_original_literal_and_type() {
        let first = cohort_scan_query::<&Bson>("activity", None);
        assert_eq!(continuation_filter(first.continuation), doc! {});
        for after in [
            Bson::String("$existing-id".into()),
            Bson::ObjectId(ObjectId::from_bytes([1; 12])),
        ] {
            let next = cohort_scan_query("activity", Some(&after));
            assert_eq!(
                continuation_filter(next.continuation),
                doc! {"$expr":{"$gt":["$_id",{"$literal":&after}]}},
            );
        }
    }
}
