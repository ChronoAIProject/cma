//! What a turn gave for the values its work asks for, written to the
//! document of the work in the same write that takes a fresh claim. A
//! worker that read the document before then cannot end the work without
//! what was written.
//!
//! How long the document is kept does not change with it. The version
//! before this one reads what is written here and hands the work in with
//! it. No version older than that one reads such a document.
use super::{millis, server_in, unavailable, MongoGuildRunStore, Record};
use cma_trigger::guild_shares::{
    work::{GuildRun, GuildValues, HOLD_SECONDS, RUN_CLAIM_SECONDS},
    GuildShareError,
};
use mongodb::{
    bson::{deserialize_from_document, doc, serialize_to_document, Document},
    options::ReturnDocument,
};

/// The write, and what the document has to be for it: the same work on
/// the same live hold, no question put, and the values as `run` read
/// them, so that of two calls of one turn neither undoes what the other
/// counted.
fn recording(
    run: &GuildRun,
    values: &GuildValues,
) -> Result<(Document, Document), GuildShareError> {
    let hold = run.hold.as_ref().ok_or(GuildShareError::Unavailable)?;
    let fence = i64::try_from(hold.fence).map_err(|_| GuildShareError::Unavailable)?;
    let mut filter = doc! {"_id":run.share_id.as_str(),"ask_key":&run.ask_key,
    "run_id":&hold.run_id,"fence":fence,"phase":"held","halted":{"$ne":true},
    "question":{"$exists":false},
    "$expr":{"$gt":[{"$add":["$held_from",millis(HOLD_SECONDS)]},"$$NOW"]}};
    match &run.values {
        Some(read) => filter.insert("values.unfit", i64::from(read.unfit)),
        None => filter.insert("values", doc! {"$exists":false}),
    };
    let values = serialize_to_document(values).map_err(|_| GuildShareError::Unavailable)?;
    let update = doc! {"$set":{"values":{"$literal":values},"claim":{"$add":["$claim",1_i64]},
    "lease_until":server_in(RUN_CLAIM_SECONDS)}};
    Ok((filter, update))
}

impl MongoGuildRunStore {
    pub(super) async fn values_recorded(
        &self,
        run: &GuildRun,
        values: &GuildValues,
    ) -> Result<Option<GuildRun>, GuildShareError> {
        let (filter, update) = recording(run, values)?;
        let row = self
            .rows
            .find_one_and_update(filter, vec![update])
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?;
        row.map(|row| {
            let record = deserialize_from_document::<Record>(row).ok();
            let record = record.and_then(Record::decode);
            record.ok_or(GuildShareError::Unavailable)
        })
        .transpose()
    }
}
