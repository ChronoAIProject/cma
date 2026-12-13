use super::*;

/// The start row selects a candidate. The normal reconciler proves its dispatch,
/// delivery and terminal from this same ownership-fenced publication transaction.
pub(in crate::store) async fn settle_published_response(
    store: &MongoSandboxStore,
    previous: &layer2_core::sandbox::Agent,
    turn: u64,
    publication: &ConversationReceipt,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    use crate::store::agent_log::{log_id, read_entry};
    let Some(start) = store
        .agent_log
        .find_one(doc! {"_id": log_id(&previous.id, turn)})
        .session(&mut *session)
        .await?
    else {
        return Ok(());
    };
    let Some(id) = read_entry(&start)
        .map_err(domain_error)?
        .originating_command()
    else {
        return Ok(());
    };
    let Some(document) = store
        .agent_commands
        .find_one(doc! {"_id": id.as_str(), "agent_id": previous.id.as_str()})
        .session(&mut *session)
        .await?
    else {
        return Ok(());
    };
    let command = records::read(&document)?;
    if command.is_published_response(previous, turn) {
        Box::pin(reconcile_record(
            store,
            document,
            command,
            Some(publication),
            session,
        ))
        .await?;
    }
    Ok(())
}
