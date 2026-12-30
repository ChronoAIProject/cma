//! Workspace claim evidence decoded from persisted BSON.

use mongodb::bson::{Bson, Document};

#[doc(hidden)]
pub mod rules;

pub fn read_admitted_victims(admitted: Option<&Document>) -> Option<(Vec<&str>, Vec<&str>)> {
    let fields = rules::victim_fields(admitted.map(|record| record.len()))?;
    let record = admitted?;
    let agents = decode_ids(record, fields.agents);
    let worktrees = agents
        .as_ref()
        .and_then(|_| decode_ids(record, fields.worktrees));
    rules::decoded_victims(agents, worktrees)
}

fn decode_ids<'a>(row: &'a Document, field: &str) -> Option<Vec<&'a str>> {
    row.get_array(field)
        .ok()?
        .iter()
        .map(Bson::as_str)
        .collect()
}

pub fn admitted_origin_present(raw: &Bson) -> bool {
    rules::origin_present(
        raw.as_document()
            .map(|lease| lease.contains_key(rules::origin_field())),
    )
}
