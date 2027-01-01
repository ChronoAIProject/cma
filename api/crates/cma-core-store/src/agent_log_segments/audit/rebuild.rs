//! Publish only a fully validated generation under exact Agent/head CAS.
use super::rules::{install_covers, install_current, install_start, InstallStart};
use super::*;
use crate::agent_access_requests::worker_rules::exactly_one_match;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::{writer_projection::Projection, PROJECTIONS};
use crate::transaction_terminal::publication::start_transaction;
use crate::transaction_terminal::GuardedTerminal as _;

// formal: core — Install one complete audit in a single transaction. | MongoDB transaction | Commit the replaced head, Agent, projection and audit together and abort any refusal. | agent_log_segments::audit::rules::commit_confirmed
pub async fn install<P: ReadPort>(
    client: &Client,
    database: &Database,
    agent: &str,
    audit: &str,
) -> Result<String, SandboxStoreError> {
    let mut session = client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut session).await.map_err(unavailable)?;
    let result = install_transaction::<P>(database, agent, audit, &mut session).await;
    match result {
        Ok(status) => {
            commit(&mut session).await?;
            Ok(status)
        }
        Err(error) => {
            let _ = session.abort_guarded().await;
            Err(error)
        }
    }
}

// formal: core — Replace the live evidence generation only over the exact captured Agent and head. | MongoDB driver, BSON and layer2_core projection | Require the complete audit and its full coverage, then write head, Agent, projection and audit in this order under their revisions and fence. | agent_log_segments::audit::rules::install_covers
async fn install_transaction<P: ReadPort>(
    database: &Database,
    agent_id: &str,
    audit: &str,
    session: &mut ClientSession,
) -> Result<String, SandboxStoreError> {
    let audits = collection(database, AUDITS);
    let row = audits
        .find_one(doc! {"_id":id(agent_id,audit)})
        .session(&mut *session)
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::NotFound)?;
    let mut progress = progress::read(row, agent_id, audit)?;
    let status = audit_status(&progress.status).ok_or_else(corrupt)?;
    match install_start(status, progress.expires_at_ms, progress.stage.is_some()) {
        InstallStart::Installed => return Ok(progress.status),
        InstallStart::Refused => return Err(SandboxStoreError::Conflict),
        InstallStart::Ready => {}
    }
    let (agent, current) = progress::current::<P>(database, agent_id, session, false).await?;
    if !install_current(
        (&agent, &progress.captured_agent),
        (&current, &progress.captured_head),
        <Agent as PartialEq>::eq,
        <Head as PartialEq>::eq,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let complete = &progress.completed;
    if !install_covers(
        complete.prefix(),
        current.last_seq,
        current.lifetime_bytes,
        current.active_ordinal,
    ) {
        return Err(corrupt());
    }
    complete
        .semantic
        .validate_aggregate(&agent)
        .map_err(SandboxStoreError::Corrupt)?;
    let mut replacement = progress.head(&progress.result_generation);
    replacement.revision = current.revision.checked_add(1).ok_or_else(corrupt)?;
    replacement.validate()?;
    let projection = bson::serialize_to_document(&Projection {
        agent_id: agent_id.into(),
        format_version: 1,
        incarnation: current.incarnation.clone(),
        evidence_generation: replacement.evidence_generation.clone(),
        through_seq: current.last_seq,
        head_revision: replacement.revision,
        record: complete.semantic.clone(),
    })
    .map_err(|_| corrupt())?;
    if !record_fits(
        StoredRecord::Projection,
        bson::serialize_to_vec(&projection)
            .map_err(|_| corrupt())?
            .len(),
    ) {
        return Err(corrupt());
    }
    let head = collection(database, HEADS)
        .replace_one(
            doc! {"_id":agent_id,"incarnation":&current.incarnation,"revision":current.revision},
            bson::serialize_to_document(&replacement).map_err(|_| corrupt())?,
        )
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    if !exactly_one_match(head.matched_count) {
        return Err(SandboxStoreError::Conflict);
    }
    let aggregate = collection(database,"agents").update_one(
        doc! {"_id":agent_id,"document_schema_version":2_i64,"agent_log_incarnation":&current.incarnation,
            "agent_log_head_revision":current.revision,"revision":agent.revision as i64},
        doc! {"$set":{"agent_log_head_revision":replacement.revision}},
    ).session(&mut *session).await.map_err(unavailable)?;
    if !exactly_one_match(aggregate.matched_count) {
        return Err(SandboxStoreError::Conflict);
    }
    collection(database, PROJECTIONS)
        .replace_one(doc! {"_id":agent_id}, projection)
        .upsert(true)
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    progress.status = "installed".into();
    let installed = audits.replace_one(doc! {"_id":&progress.id,"status":"complete","fence":progress.fence,"step":progress.step},progress.document()?)
        .session(session).await.map_err(unavailable)?;
    if !exactly_one_match(installed.matched_count) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(progress.status)
}
