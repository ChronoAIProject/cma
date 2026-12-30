//! Probe caller-supplied collection filters in one MongoDB snapshot.
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{Hint, ReadConcern},
    Collection,
};
use std::{collections::BTreeSet, time::Duration};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("presence_probe_spec.rs");

pub struct PresenceQuery<'a> {
    pub collection: &'a Collection<Document>,
    pub filter: &'a Document,
}

/// Return one presence bit per supplied filter in order. An incomplete probe returns `None`.
// formal: blocked — Read the collection catalog before sending a snapshot aggregate, then consume its cursor to completion. | presence_probe::snapshot_presence_probe_preserves_commands_and_order
pub async fn probe(
    requests: &[PresenceQuery<'_>],
    first_index: Option<&str>,
    deadline: Duration,
) -> Option<Vec<bool>> {
    let first = requests.first()?;
    let names: BTreeSet<_> = requests
        .iter()
        .map(|request| request.collection.name())
        .collect();
    let names: Vec<_> = names.into_iter().collect();
    let namespace = first.collection.namespace();
    let database = first.collection.client().database(&namespace.db);
    let actual = database
        .list_collection_names()
        .filter(doc! {"name":{"$in":names.clone()},"type":"collection"})
        .await
        .ok()?;
    let actual: Vec<_> = actual.iter().map(String::as_str).collect();
    if !catalog_matches(&names, &actual) {
        return None;
    }
    let mut pipeline = branch(first.filter, 0);
    for (index, request) in requests.iter().enumerate().skip(1) {
        if !database_matches(&namespace.db, &request.collection.namespace().db) {
            return None;
        }
        let index = i64::try_from(index).ok()?;
        pipeline.push(doc! {
            "$unionWith": {
                "coll": request.collection.name(),
                "pipeline": branch(request.filter, index),
            },
        });
    }
    let mut command = first
        .collection
        .aggregate(pipeline)
        .read_concern(ReadConcern::snapshot())
        .allow_disk_use(false)
        .max_time(deadline);
    if let Some(index) = first_index {
        command = command.hint(Hint::Name(index.into()));
    }
    let mut cursor = command.await.ok()?;
    let mut present = vec![false; requests.len()];
    while let Some(row) = cursor.try_next().await.ok()? {
        let slot = presence_slot(row.get_i64("probe").ok(), row.len(), &present)?;
        present[slot] = true;
    }
    Some(present)
}

// formal: blocked — Assemble a MongoDB pipeline using the opaque BSON filter and exact branch slot. | presence_probe::snapshot_presence_probe_preserves_commands_and_order
fn branch(filter: &Document, index: i64) -> Vec<Document> {
    vec![
        doc! {"$match":filter.clone()},
        doc! {"$limit":1_i64},
        doc! {"$project":{"_id":0,"probe":{"$literal":index}}},
    ]
}

/// Rule — Require the same row count and admit only listed collection names.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    presence_probe_catalog_rule(names, actual, matches)
))]
pub fn catalog_matches(names: &[&str], actual: &[&str]) -> bool {
    if names.len() != actual.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= actual.len(), names.len() == actual.len(),
            forall |i: int| #![trigger actual@[i]@]
                0 <= i < index ==> exists |j: int| 0 <= j < names@.len()
                    && #[trigger] names@[j]@ == actual@[i]@,
        decreases actual.len() - index
    ))]
    while index < actual.len() {
        let name = actual[index];
        if crate::migrations::rules::migration_position(names, name).is_none() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if presence_probe_catalog_rule(names, actual, true) {
                    assert(exists |j: int| 0 <= j < names@.len()
                        && #[trigger] names@[j]@ == actual@[index as int]@);
                    let witness = choose |j: int| 0 <= j < names@.len()
                        && #[trigger] names@[j]@ == actual@[index as int]@;
                    assert(names@[witness]@ != name@);
                }
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |i: int| #![trigger actual@[i]@]
            0 <= i < actual@.len() implies exists |j: int| 0 <= j < names@.len()
                && #[trigger] names@[j]@ == actual@[i]@
        by {
            assert(i < index);
        }
    }
    true
}

/// Rule — Accept the branch only if it names the first collection's database exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    presence_probe_database_rule(first, branch, matches)
))]
pub fn database_matches(first: &str, branch: &str) -> bool {
    first == branch
}

/// Rule — A single signed slot field identifies one in-range slot that has not appeared.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    presence_probe_row_rule(index, field_count, present, result)
))]
pub fn presence_slot(index: Option<i64>, field_count: usize, present: &[bool]) -> Option<usize> {
    match index {
        Some(index) if index >= 0 && (index as i128) < present.len() as i128 => {
            let slot = index as usize;
            if present[slot] || field_count != 1 {
                return None;
            }
            Some(slot)
        }
        _ => None,
    }
}
