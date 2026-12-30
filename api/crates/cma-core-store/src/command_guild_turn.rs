//! Read the launch grant that began the current Guild turn.

use layer2_core::sandbox::agent_io::GUILD_LAUNCH_AUTHORITY_PREFIX;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

pub mod rules;

use rules::{prefix_end, running_turn, Lookup};

const AUTHORITY: &str = "record.receipt.envelope.authorization.authority_id";

// formal: core — Read only the exact current turn and its projected Guild launch authority. | command_guild_turn::rules::running_turn
pub async fn read(
    commands: &Collection<Document>,
    agent: &str,
    active: Option<u64>,
    lookup: Lookup,
    session: &mut ClientSession,
) -> mongodb::error::Result<Option<String>> {
    let Some((filter, projection)) = plan_query(agent, active, lookup) else {
        return Ok(None);
    };
    let row = commands
        .find_one(filter)
        .projection(projection)
        .session(session)
        .await?;
    Ok(row.as_ref().and_then(read_grant).map(str::to_owned))
}

// formal: core — Encode the same bounded grant selector and authority-only projection. | command_guild_turn::rules::running_turn
pub fn plan_query(
    agent: &str,
    active: Option<u64>,
    lookup: Lookup,
) -> Option<(Document, Document)> {
    let turn = running_turn(lookup, active)?;
    let prefix = GUILD_LAUNCH_AUTHORITY_PREFIX;
    let granted = format!("^\\Q{prefix}\\E");
    let filter = doc! {
        "agent_id": agent,
        "status": {"$in": crate::command_records::UNFINISHED},
        "record.work.dispatch.turn_sequence": turn,
        AUTHORITY: {"$regex": granted},
    };
    Some((filter, doc! {"_id": 0, AUTHORITY: 1}))
}

// formal: core — mongodb::bson::Document extracts only the authority field. The checked byte offset is a UTF-8 boundary because the query and decoder share the same string prefix. | command_guild_turn::rules::prefix_end
pub fn read_grant(row: &Document) -> Option<&str> {
    let authority = row
        .get_document("record")
        .and_then(|record| record.get_document("receipt"))
        .and_then(|receipt| receipt.get_document("envelope"))
        .and_then(|envelope| envelope.get_document("authorization"))
        .and_then(|authorization| authorization.get_str("authority_id"))
        .ok()?;
    let end = prefix_end(
        authority.as_bytes(),
        GUILD_LAUNCH_AUTHORITY_PREFIX.as_bytes(),
    )?;
    authority.get(end..)
}
