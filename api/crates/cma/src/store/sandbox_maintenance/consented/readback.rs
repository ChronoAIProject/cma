use super::*;

pub(super) async fn reconcile(
    store: &MongoSandboxStore,
    receipt: &Receipt,
    time: Timestamp,
) -> Result<bool, AgentAccessError> {
    if !crate::store::sandbox_maintenance::reconcile(store, &receipt.maintenance, time)
        .await
        .map_err(|_| AgentAccessError::Unavailable)?
    {
        return Ok(false);
    }
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(|_| AgentAccessError::Unavailable)?;
    let actual = store
        .agent_access_requests
        .find_one(doc! { "_id": &receipt.access.id })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|_| AgentAccessError::Unavailable)?;
    Ok(actual.as_ref().map(access::read).transpose()?.as_ref() == Some(&receipt.access))
}
