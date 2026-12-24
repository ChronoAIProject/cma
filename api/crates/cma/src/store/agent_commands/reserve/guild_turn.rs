//! What the command store asks about a running turn that was begun for
//! Guild under a launch grant.
use layer2_core::sandbox::{agent_io::AgentCommand, Agent};
use mongodb::{bson::doc, ClientSession};

use super::super::records;
use crate::store::sandbox_mongo::MongoSandboxStore;

/// Whether `command` would add input to a running turn that was begun for
/// Guild. Such a turn stays the task Guild sent; it can still be interrupted.
pub(in crate::store::agent_commands) async fn steers_guild_turn(
    store: &MongoSandboxStore,
    agent: &Agent,
    command: &AgentCommand,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    if !matches!(command, AgentCommand::Steer { .. }) {
        return Ok(false);
    }
    Ok(guild_turn(store, agent, session).await?.is_some())
}

/// The launch grant under which the Agent's running turn was begun, if it
/// was begun under one.
///
/// The server is asked one thing: whether an unfinished command admitted
/// under a launch grant began that turn. Only that command's authority is
/// read back, so a row that has nothing to do with Guild, readable or not,
/// cannot change the answer.
pub(in crate::store) async fn guild_turn(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> mongodb::error::Result<Option<String>> {
    let Some(turn) = agent.conversation.active_turn else {
        return Ok(None);
    };
    // A turn a stored command began is within range. Any other is not Guild's.
    let Ok(turn) = i64::try_from(turn) else {
        return Ok(None);
    };
    const AUTHORITY: &str = "record.receipt.envelope.authorization.authority_id";
    let prefix = layer2_core::sandbox::agent_io::GUILD_LAUNCH_AUTHORITY_PREFIX;
    // Quoted, so the prefix is matched as it is written.
    let granted = format!("^\\Q{prefix}\\E");
    let begun = store
        .agent_commands
        .find_one(doc! {
            "agent_id": agent.id.as_str(),
            "status": {"$in": records::UNFINISHED},
            "record.work.dispatch.turn_sequence": turn,
            AUTHORITY: {"$regex": granted},
        })
        .projection(doc! {"_id": 0, AUTHORITY: 1})
        .session(session)
        .await?;
    Ok(begun.and_then(|row| {
        let authority = row
            .get_document("record")
            .and_then(|record| record.get_document("receipt"))
            .and_then(|receipt| receipt.get_document("envelope"))
            .and_then(|envelope| envelope.get_document("authorization"))
            .and_then(|authorization| authorization.get_str("authority_id"))
            .ok()?;
        authority.strip_prefix(prefix).map(str::to_owned)
    }))
}
