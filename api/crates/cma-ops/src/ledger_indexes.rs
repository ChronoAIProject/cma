//! Read-only, bounded index qualification. Never trust a key-pattern hint alone.
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};

use crate::decisions::{
    closed_index_cursor, complete_index_options, decode_index_boolean, index_batch_allowed,
    index_field_allowed, index_list, index_name_allowed, index_read, IndexBoolean, IndexRead,
    IndexResponseError,
};

#[derive(Debug, PartialEq, Eq)]
pub struct AuthorityUnavailable;

type Result<T> = std::result::Result<T, AuthorityUnavailable>;

// formal: blocked — MongoDB run_command executes the proved index_list and index_read plans, with BSON response decoding.
pub async fn read(database: &Database, collection: &str) -> Result<Vec<Document>> {
    let list = index_list(collection);
    let response = database
        .run_command(doc! {"listIndexes":list.collection,"cursor":{"batchSize":list.batch_size},"maxTimeMS":list.max_time_ms})
        .await
        .map_err(|_| AuthorityUnavailable)?;
    match index_read(list.collection, decode_index_response(&response)) {
        IndexRead::Return(batch) => Ok(batch),
        IndexRead::KillAndRefuse {
            collection,
            cursor,
            max_time_ms,
        } => {
            // Release a server cursor without consuming an unbounded inventory.
            let _ = database
                .run_command(
                    doc! {"killCursors":collection,"cursors":[cursor],"maxTimeMS":max_time_ms},
                )
                .await;
            Err(AuthorityUnavailable)
        }
        IndexRead::Refuse => Err(AuthorityUnavailable),
    }
}

// formal: core — Decode MongoDB cursor fields and refuse a live cursor before reading its first batch. | decisions::closed_index_cursor
fn decode_index_response(
    response: &Document,
) -> std::result::Result<Vec<Document>, IndexResponseError> {
    let cursor = response
        .get_document("cursor")
        .map_err(|_| IndexResponseError::Incomplete)?;
    let id = cursor
        .get_i64("id")
        .map_err(|_| IndexResponseError::Incomplete)?;
    if !closed_index_cursor(id) {
        return Err(IndexResponseError::OpenCursor(id));
    }
    let batch = cursor
        .get_array("firstBatch")
        .map_err(|_| IndexResponseError::Incomplete)?;
    decode_batch(batch).map_err(|_| IndexResponseError::Incomplete)
}

// formal: core — Project every BSON index document from a nonempty bounded batch. | decisions::index_batch_allowed
fn decode_batch(batch: &[Bson]) -> Result<Vec<Document>> {
    if !index_batch_allowed(batch.len()) {
        return Err(AuthorityUnavailable);
    }
    batch
        .iter()
        .map(|value| value.as_document().cloned().ok_or(AuthorityUnavailable))
        .collect()
}

// formal: core — Match ordered BSON keys and require exactly one complete index with a bounded name. | decisions::complete_index_options
pub fn complete_name(inventory: &[Document], keys: &Document) -> Result<String> {
    let mut matching = inventory.iter().filter(|index| {
        index
            .get_document("key")
            .is_ok_and(|key| key.iter().eq(keys.iter()))
    });
    let index = matching.next().ok_or(AuthorityUnavailable)?;
    if !complete_index_options(
        matching.next().is_some(),
        boolean_option(index, "sparse"),
        boolean_option(index, "hidden"),
        matches!(index.get("unique"), None | Some(Bson::Boolean(_))),
        index.keys().any(|field| !index_field_allowed(field)),
    ) {
        return Err(AuthorityUnavailable);
    }
    let name = index.get_str("name").map_err(|_| AuthorityUnavailable)?;
    if !index_name_allowed(name.len(), name.chars().any(char::is_control)) {
        return Err(AuthorityUnavailable);
    }
    Ok(name.to_owned())
}

// formal: blocked — MongoDB BSON Document supplies the value tag to decode_index_boolean.
fn boolean_option(index: &Document, field: &str) -> Option<bool> {
    decode_index_boolean(match index.get(field) {
        None => IndexBoolean::Missing,
        Some(Bson::Boolean(value)) => IndexBoolean::Present(*value),
        Some(_) => IndexBoolean::Malformed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Document {
        doc! {"v":2,"name":"full_fixture","key":{"worktree_id":1,"_id":1}}
    }

    #[test]
    fn ledger_indexes_require_a_complete_batch() {
        assert_eq!(
            decode_index_response(&doc! {"cursor": {"id": 0_i64, "firstBatch": [full()]}}),
            Ok(vec![full()])
        );
        assert_eq!(
            decode_index_response(&doc! {"cursor": {"id": -1_i64}}),
            Err(IndexResponseError::OpenCursor(-1))
        );
        assert_eq!(
            decode_index_response(&doc! {"cursor": {"id": 0_i64}}),
            Err(IndexResponseError::Incomplete)
        );
        let entry = Bson::Document(full());
        assert_eq!(decode_batch(&vec![entry.clone(); 64]), Ok(vec![full(); 64]));
        assert_eq!(
            decode_batch(&vec![entry.clone(); 65]),
            Err(AuthorityUnavailable)
        );
        assert_eq!(
            decode_batch(&[entry, Bson::Null]),
            Err(AuthorityUnavailable)
        );
        assert_eq!(decode_batch(&[]), Err(AuthorityUnavailable));
    }

    #[test]
    fn complete_indexes_allow_only_explicit_safe_options() {
        let keys = doc! {"worktree_id":1,"_id":1};
        let mut index = full();
        assert_eq!(
            complete_name(&[index.clone()], &keys).unwrap(),
            "full_fixture"
        );
        index.extend(doc! {"unique":true,"sparse":false,"hidden":false,"background":true});
        assert!(complete_name(&[index], &keys).is_ok());
        assert_eq!(
            complete_name(
                &[doc! {"v":2,"name":"_id_","key":{"_id":1}}],
                &doc! {"_id":1}
            )
            .unwrap(),
            "_id_"
        );
    }

    #[test]
    fn incomplete_ambiguous_or_reordered_indexes_refuse() {
        let keys = doc! {"worktree_id":1,"_id":1};
        for (field, value) in [
            (
                "partialFilterExpression",
                Bson::Document(doc! {"state":"deleted"}),
            ),
            ("sparse", Bson::Boolean(true)),
            ("hidden", Bson::Boolean(true)),
            ("collation", Bson::Document(doc! {"locale":"en"})),
            ("expireAfterSeconds", Bson::Int32(60)),
            ("unique", Bson::Null),
            ("sparse", Bson::Null),
            ("unreviewedOption", Bson::Boolean(false)),
            ("name", Bson::String(String::new())),
        ] {
            let mut index = full();
            index.insert(field, value);
            assert!(complete_name(&[index], &keys).is_err(), "{field}");
        }
        assert!(complete_name(&[], &keys).is_err());
        assert!(complete_name(&[full(), full()], &keys).is_err());
        assert!(complete_name(&[full()], &doc! {"_id":1,"worktree_id":1}).is_err());
    }
}
