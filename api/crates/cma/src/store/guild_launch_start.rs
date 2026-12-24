//! What a launch writes inside the command store's own transactions: the use
//! with the command that is reserved for it, and the start with the turn
//! that command begins. Both read the grant and its share in that
//! transaction and let the model decide; the grant document is written each
//! time, so MongoDB orders them against whatever ends the grant. A stop
//! recorded against the use is read there too.
use layer2_core::{
    guild_shares::{
        launch::{GuildLaunchAdmission, GuildLaunchGrant, GuildLaunchUseState},
        AgentFacts, GuildShare, GuildShareId,
    },
    sandbox::agent_io::{
        AdmittedAgentCommand, CommandDispatch, CommandLedgerError, CommandReservation,
    },
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

use super::{marks, server_now, stored, uses::UseRecord, Record, GRANTS, USES};
use crate::store::{
    agent_commands::ApplyError, durability::majority_collection, sandbox_mongo::MongoSandboxStore,
};

/// The grant as this transaction sees it, with the server's clock.
pub(super) async fn grant_now(
    database: &Database,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<(GuildLaunchGrant, String)>, ApplyError> {
    let mut rows = majority_collection::<Document>(database, GRANTS)
        .aggregate([
            doc! {"$match":{"_id":id}},
            doc! {"$addFields":{"now":server_now()}},
        ])
        .session(&mut *session)
        .await?;
    let Some(mut row) = rows.next(session).await.transpose()? else {
        return Ok(None);
    };
    let now = row
        .remove("now")
        .and_then(|now| now.as_str().map(str::to_owned))
        .ok_or(CommandLedgerError::Corrupt)?;
    let grant = mongodb::bson::deserialize_from_document::<Record>(row)
        .map_err(|_| CommandLedgerError::Corrupt)?
        .decode()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    Ok(Some((grant, now)))
}

async fn share(
    database: &Database,
    id: &GuildShareId,
    session: &mut ClientSession,
) -> Result<Option<GuildShare>, ApplyError> {
    crate::store::guild_shares::read_in(database, id, session)
        .await?
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt.into())
}

/// Reservation: the grant must be the one the caller judged, still covering
/// its share and unexpired on the server's clock. Its admission fence
/// advances and the use is recorded with the command.
pub(in crate::store) async fn admit(
    store: &MongoSandboxStore,
    admission: &GuildLaunchAdmission,
    request: &CommandReservation,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let refused = CommandLedgerError::NotAdmissible;
    let database = store.guild_share_database();
    let admitted = admission.admitted(request).ok_or(refused.clone())?;
    let id = admission.grant.grant_id.as_str();
    let (grant, now) = grant_now(&database, id, session)
        .await?
        .ok_or(refused.clone())?;
    let share = share(&database, &grant.share_id, session)
        .await?
        .ok_or(refused.clone())?;
    if grant != admission.grant || !grant.open_at(&share, &now) {
        return Err(refused.into());
    }
    let fenced = majority_collection::<Document>(&database, GRANTS)
        .update_one(
            doc! {"_id":id,"state":grant.state.as_str(),
            "admission_fence":stored(grant.admission_fence).map_err(|_| CommandLedgerError::Corrupt)?,
            "$expr":{"$gt":["$expires_at",server_now()]}},
            doc! {"$inc":{"admission_fence":1_i64}},
        )
        .session(&mut *session)
        .await?;
    if fenced.matched_count != 1 {
        return Err(refused.into());
    }
    // A duplicate insert would abort the transaction, so look first. The
    // unique indexes still decide between two reservations that both looked.
    let uses = majority_collection::<Document>(&database, USES);
    let taken = uses
        .find_one(doc! {"share_id":grant.share_id.as_str(),
        "$or":[{"use_key":&admission.use_key},{"open":true}]})
        .projection(doc! {"_id":1})
        .session(&mut *session)
        .await?;
    if taken.is_some() {
        return Err(refused.into());
    }
    let record = UseRecord::new(&admitted).map_err(|_| CommandLedgerError::Invalid)?;
    majority_collection::<UseRecord>(&database, USES)
        .insert_one(record)
        .session(session)
        .await?;
    Ok(())
}

/// Whether an answer to a pending approval may be taken. An answer lets the
/// turn that asked go on with the call it asked about, and a turn begun
/// under a launch grant goes on only while that grant stands and no stop
/// interrupts the turn: once the grant has ended or run out, or such a stop
/// is recorded, no answer is taken, whoever gives it, and the call waits
/// for the turn to be stopped. Read in the transaction that would record
/// the answer, before anything is sent to the runtime. An answer that is
/// taken ends the wait recorded for its approval in that transaction.
pub(in crate::store) async fn answerable(
    store: &MongoSandboxStore,
    agent: &layer2_core::sandbox::Agent,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let Some(id) = crate::store::agent_commands::reserve::guild_turn(store, agent, session).await?
    else {
        return Ok(true);
    };
    let database = store.guild_share_database();
    let Some((grant, now)) = grant_now(&database, &id, session).await? else {
        return Ok(false);
    };
    let share = share(&database, &grant.share_id, session).await?;
    if !share.is_some_and(|share| grant.open_at(&share, &now)) {
        return Ok(false);
    }
    match agent.conversation.active_turn {
        Some(turn) => marks::answer_in(&database, &grant, turn, session).await,
        None => Ok(true),
    }
}

/// Dispatch: taking the start is part of beginning the turn. The share's
/// current document and the grant are read here, the model decides whether
/// the grant still covers the share and has a start left on the server's
/// clock, and the count is written only against the values that were read.
/// A command whose use has a stop recorded against it begins no turn.
/// Any refusal aborts the transaction: no turn begins and nothing is counted.
pub(in crate::store) async fn start(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    dispatch: &CommandDispatch,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let refused = CommandLedgerError::Conflict;
    let envelope = &command.receipt.envelope;
    let limits = store.guild_launch.limits().ok_or(refused.clone())?;
    let id = envelope.guild_launch_grant().ok_or(refused.clone())?;
    let database = store.guild_share_database();
    let (grant, now) = grant_now(&database, id, session)
        .await?
        .ok_or(refused.clone())?;
    let share = share(&database, &grant.share_id, session)
        .await?
        .ok_or(refused.clone())?;
    if !grant.admits(envelope) {
        return Err(refused.into());
    }
    let next = grant
        .started(&share, &now, &limits)
        .map_err(|_| refused.clone())?;
    if let Some(previous) = share.previous_agent_id() {
        let row = store
            .agents
            .find_one(doc! {"_id":previous.as_str()})
            .session(&mut *session)
            .await?;
        let facts = row
            .as_ref()
            .map(crate::store::agents::read_agent)
            .transpose()
            .map_err(|_| CommandLedgerError::Corrupt)?
            .as_ref()
            .map(AgentFacts::of);
        if facts.is_some_and(|facts| facts.holds_handover()) {
            return Err(refused.into());
        }
    }
    if crate::store::account_deletions::fence_subject_in_session(&database, &grant.owner, session)
        .await?
    {
        return Err(refused.into());
    }
    let count = |value: u64| stored(value).map_err(|_| CommandLedgerError::Corrupt);
    let counted = majority_collection::<Document>(&database, GRANTS)
        .update_one(
            doc! {"_id":id,"state":grant.state.as_str(),
            "mapping_version":count(grant.mapping_version)?,
            "used_total":count(grant.used_total)?,"usage_day":&grant.usage_day,
            "used_today":count(grant.used_today)?,
            "$expr":{"$and":[
                {"$gt":["$expires_at",server_now()]},
                // The day the start is counted in is still the server's day.
                {"$eq":[{"$substrBytes":[server_now(),0,10]},&next.usage_day]},
            ]}},
            doc! {"$set":{"used_total":count(next.used_total)?,
            "used_today":count(next.used_today)?,"usage_day":&next.usage_day}},
        )
        .session(&mut *session)
        .await?;
    if counted.matched_count != 1 {
        return Err(refused.into());
    }
    let turn = count(dispatch.turn_sequence)?;
    let started = majority_collection::<Document>(&database, USES)
        .find_one_and_update(
            doc! {"share_id":grant.share_id.as_str(),"open":true,"grant_id":id,
            "command_id":envelope.command_id.as_str(),
            "state":GuildLaunchUseState::Admitted.as_str()},
            doc! {"$set":{"state":GuildLaunchUseState::Started.as_str(),
            "turn_sequence":turn,"started_at":&now}},
        )
        .projection(doc! {"_id":1})
        .session(&mut *session)
        .await?
        .ok_or(refused.clone())?;
    let use_id = started
        .get_str("_id")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if marks::stopped_in(&database, use_id, session).await? {
        return Err(refused.into());
    }
    Ok(())
}
