//! Bounded original-request candidates for one disconnected Agent after restart.
//! An empty result is not KnownAbort and cannot authorize ordinary reconnect.
use super::rules::{agent_candidate, agent_lookup_accepted, agent_page_bytes};
use super::*;
use crate::agent_capacity_recovery::lineage_cursor::recovery_lineage_cursor_advances;
use layer2_core::AgentId;

// formal: core — Return every stored request of one Agent, or refuse an invalid, unordered or oversized set. | adapter | Read at most 33 projected rows by the Agent index and stop at the first invalid row. | agent_capacity_recovery::discovery::rules::agent_candidate
pub async fn page(
    store: &CoreStore,
    agent_id: &AgentId,
) -> Result<Vec<RecoveryRequest>, RecoveryError> {
    if !agent_lookup_accepted(agent_id.as_str().as_bytes()) {
        return Err(RecoveryError::InvalidEvidence);
    }
    let mut rows = store
        .capacity_recovery_rows()
        .find(doc! {"agent_id": agent_id.as_str(), "format_version": 2_i64})
        .sort(doc! {"_id": 1})
        .hint(Hint::Name("agent_capacity_recovery_agent".into()))
        .collation(Collation::builder().locale("simple").build())
        .projection(doc! {"_id": 1, "format_version": 1, "agent_id": 1,
        "work.request": 1, "work.revision": 1, "work.phase": 1})
        .limit(i64::from(PAGE_SIZE + 1))
        .batch_size(PAGE_SIZE + 1)
        .max_time(Duration::from_millis(1000))
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let mut requests = Vec::new();
    let mut bytes = 0_usize;
    let mut previous: Option<String> = None;
    while let Some(row) = rows
        .try_next()
        .await
        .map_err(|_| RecoveryError::Unavailable)?
    {
        let size = bson::serialize_to_vec(&row)
            .map_err(|_| RecoveryError::InvalidEvidence)?
            .len();
        bytes = agent_page_bytes(bytes, size).ok_or(RecoveryError::Unavailable)?;
        if !page_has_room(requests.len()) {
            return Err(RecoveryError::Unavailable);
        }
        let work = row
            .get_document("work")
            .map_err(|_| RecoveryError::InvalidEvidence)?;
        let request: RecoveryRequest = bson::deserialize_from_document(
            work.get_document("request")
                .map_err(|_| RecoveryError::InvalidEvidence)?
                .clone(),
        )
        .map_err(|_| RecoveryError::InvalidEvidence)?;
        let key = request.key()?;
        let identity = CandidateRequest {
            key: &key,
            agent: request.agent_id.as_str(),
        };
        if !agent_candidate(agent_id.as_str(), &identity, &stored_row(&row, work))
            || !recovery_lineage_cursor_advances(
                previous.as_ref().map(String::as_bytes),
                key.as_bytes(),
            )
        {
            return Err(RecoveryError::InvalidEvidence);
        }
        previous = Some(key);
        requests.push(request);
    }
    Ok(requests)
}
