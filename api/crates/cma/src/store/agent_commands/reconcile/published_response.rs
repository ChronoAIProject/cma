use cma_core_store::published_response_settlement::{
    read_candidate,
    rules::{followup, Evidence, Followup},
};

use super::*;

/// The start row selects a candidate. The normal reconciler proves its dispatch,
/// delivery and terminal from this same ownership-fenced publication transaction.
// formal: core — Carry out the ordered candidate read and settle only its admissible source. | published_response_settlement::rules::followup
pub(in crate::store) async fn settle_published_response(
    store: &MongoSandboxStore,
    previous: &layer2_core::sandbox::Agent,
    turn: u64,
    publication: &ConversationReceipt,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    use crate::store::agent_log::{log_id, read_entry};
    let start = log_id(&previous.id, turn);
    let candidate = read_candidate(
        &store.agent_log,
        &store.agent_commands,
        previous.id.as_str(),
        &start,
        session,
        |row| Ok::<_, ApplyError>(read_entry(row).map_err(domain_error)?.originating_command()),
    )
    .await?
    .map(|row| {
        let command = records::read(&row)?;
        Ok::<_, CommandLedgerError>((
            command.is_published_response(previous, turn),
            (row, command),
        ))
    })
    .transpose()?;
    if let Followup::Settle((row, command)) = followup::<(), _>(Evidence::Source(candidate)) {
        Box::pin(reconcile_record(
            store,
            row,
            command,
            Some(publication),
            session,
        ))
        .await?;
    }
    Ok(())
}
