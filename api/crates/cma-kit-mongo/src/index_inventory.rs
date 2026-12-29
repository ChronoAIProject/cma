//! Parse and compare complete MongoDB index inventories.

use mongodb::{
    bson::{doc, Document},
    error::ErrorKind,
    Database,
};

mod rules;
use rules::IndexProbe as Probe;

#[cfg(verus_keep_ghost)]
include!("index_inventory_spec.rs");

/// Read the first bounded index-inventory reply, treating a missing collection
/// as absent. The caller can account for the original reply before decoding it.
// formal: blocked — Return the original reply, recognize a missing collection, and refuse all other driver errors. | mongodb | The driver runs the command and supplies the error code to inventory_reply. | topology_query::index_inventory_preserves_command_and_missing_namespace
pub async fn read_if_present(
    database: &Database,
    collection: &str,
) -> Result<Option<Document>, &'static str> {
    let plan = rules::list_indexes_plan(collection);
    let mut command = Document::new();
    command.insert(plan.command, plan.collection);
    command.insert("cursor", doc! {"batchSize": plan.batch_size});
    command.insert("maxTimeMS", plan.max_time_ms);
    let response = database.run_command(command).await;
    rules::inventory_reply(response.map_err(|error| match error.kind.as_ref() {
        ErrorKind::Command(command) => Some(command.code),
        _ => None,
    }))
}

// formal: core — Decode the cursor id before accepting one complete document batch. | BSON boundary | The driver supplies cursor and batch shapes, signed integer extraction and the original documents. Clone the returned documents in order. | index_inventory::rules::read_entries
pub fn entries(response: &Document) -> Result<Vec<Document>, &'static str> {
    let cursor = response.get_document("cursor").ok();
    let id = cursor.map(|cursor| {
        cursor
            .get_i64("id")
            .or_else(|_| cursor.get_i32("id").map(i64::from))
            .ok()
    });
    let entries = rules::read_entries(id, || {
        cursor
            .and_then(|cursor| cursor.get_array("firstBatch").ok())
            .map(|batch| {
                let mut rows = Vec::new();
                for row in batch {
                    let document = row.as_document();
                    // Keep the first invalid projection for the batch rule to reject.
                    rows.push(document);
                    if document.is_none() {
                        break;
                    }
                }
                rows
            })
    })?;
    Ok(entries.into_iter().cloned().collect())
}

// formal: core — Report a missing index, accept the exact matching definition, and reject default collation, ambiguous matches or drift. | BSON boundary | Translate collation fields and supply name, key and option observations on demand. Clone the desired definition only when the core requests creation. | index_inventory::rules::strict_index
pub fn strict_missing(
    existing: &[Document],
    desired: &Document,
) -> Result<Vec<Document>, &'static str> {
    let collations: Vec<_> = existing
        .iter()
        .map(|index| (index.get_str("name").ok(), index.contains_key("collation")))
        .collect();
    let verdict = rules::strict_index(&collations, |(position, probe)| {
        let index = &existing[position];
        match probe {
            Probe::Name => index.get("name") == desired.get("name"),
            Probe::Keys => same_keys(
                index.get_document("key").ok(),
                desired.get_document("key").ok(),
            ),
            Probe::Options => same_options(index, desired),
        }
    });
    let selected = rules::pending_index(verdict, desired)?;
    Ok(selected.into_iter().cloned().collect())
}

// formal: core — Require two present key documents with equal fields in order. | BSON boundary | Borrow each document's ordered fields and use BSON field-value equality at the supplied positions. | index_inventory::rules::ordered_keys
fn same_keys(left: Option<&Document>, right: Option<&Document>) -> bool {
    let left = left.map(|keys| keys.iter().collect::<Vec<_>>());
    let right = right.map(|keys| keys.iter().collect::<Vec<_>>());
    rules::ordered_keys(left.as_deref(), right.as_deref(), |(left, right)| {
        left == right
    })
}

// formal: core — Compare every desired non-key option and disallow unlisted options other than v and ns. | BSON boundary | Borrow the field lists and use the original BSON lookup, equality and key presence. | index_inventory::rules::index_options
fn same_options(index: &Document, desired: &Document) -> bool {
    let expected: Vec<_> = desired
        .iter()
        .map(|(name, value)| (name.as_str(), value))
        .collect();
    let observed: Vec<_> = index.keys().map(String::as_str).collect();
    rules::index_options(
        &expected,
        &observed,
        |(name, value)| index.get(name) == Some(value),
        |name| desired.contains_key(name),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;
    #[test]
    fn candidate_partial_filter_is_compared_exactly() {
        let index =
            doc! {"name":"pending","key":{"ready":1},"partialFilterExpression":{"pending":true}};
        assert!(strict_missing(std::slice::from_ref(&index), &index)
            .unwrap()
            .is_empty());
        for partial in [None, Some(doc! {"pending":false})] {
            let mut drift = index.clone();
            drift.remove("partialFilterExpression");
            if let Some(partial) = partial {
                drift.insert("partialFilterExpression", partial);
            }
            assert!(strict_missing(&[drift], &index).is_err());
        }
    }
    #[test]
    fn generic_inventory_refuses_drift_and_reconciles_exact_indexes() {
        for index in [
            doc! {"name":"time_desc","key":{"at":-1,"_id":-1}},
            doc! {"name":"owner_state","key":{"owner":1,"state":1}},
        ] {
            assert_eq!(strict_missing(&[], &index).unwrap(), vec![index.clone()]);
            assert!(strict_missing(std::slice::from_ref(&index), &index)
                .unwrap()
                .is_empty());
            for (key, value) in [
                ("unique", mongodb::bson::Bson::Boolean(true)),
                ("hidden", true.into()),
                ("expireAfterSeconds", 5.into()),
                ("collation", doc! {"locale":"en"}.into()),
            ] {
                let mut drift = index.clone();
                drift.insert(key, value);
                assert!(strict_missing(&[drift], &index).is_err());
            }
            assert!(strict_missing(&[index.clone(), index.clone()], &index).is_err());
            assert!(strict_missing(
                &[doc! {"name":"_id_","key":{"_id":1},"collation":{"locale":"en"}}],
                &index
            )
            .is_err());
        }
    }
}
