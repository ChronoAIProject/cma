//! Single-collection reads of stored Agent access requests.

use layer2_core::sandbox::agent_access::AgentAccessError;
use mongodb::{bson::doc, bson::Document, ClientSession, Collection};

use super::worker::{WorkerStoreError, ACTIVE};
use super::{read, AgentAccessRecord};

// formal: blocked — Fetch and decode the exact request, preserving absence and read failure. | MongoDB and BSON | The driver reads the request envelope and the store codec validates it. | agent_access_worker::access_request_reads_preserve_identity_and_history_order
pub async fn find_request(
    requests: &Collection<Document>,
    id: &str,
    decode: impl FnOnce(&Document) -> Result<AgentAccessRecord, String>,
) -> Result<Option<AgentAccessRecord>, AgentAccessError> {
    requests
        .find_one(doc! {"_id": id})
        .await
        .map_err(|_| AgentAccessError::Unavailable)?
        .as_ref()
        .map(|value| read(value, decode))
        .transpose()
}

// formal: blocked — Read the owner's outstanding requests before request history in the caller's snapshot. | MongoDB and BSON | The same session supplies both cursors, each with its own limit and stable ordering, and decode failure ends the read. | agent_access_worker::access_request_reads_preserve_identity_and_history_order
pub async fn list_owner_requests(
    requests: &Collection<Document>,
    session: &mut ClientSession,
    agent: &str,
    owner: &str,
    decode: impl Fn(&Document) -> Result<AgentAccessRecord, String>,
) -> Result<Vec<AgentAccessRecord>, WorkerStoreError> {
    let mut records = Vec::new();
    // Keep outstanding consent visible even after a long request history.
    for phases in [doc! {"$in": ACTIVE}, doc! {"$nin": ACTIVE}] {
        let mut cursor = requests
            .find(doc! {"record.requester.agent_id": agent,
            "record.requester.owner": owner, "record.phase": phases})
            .sort(doc! {"record.created_at": -1, "_id": 1})
            .limit(100)
            .session(&mut *session)
            .await?;
        while cursor.advance(&mut *session).await? {
            records.push(read(&cursor.deserialize_current()?, &decode)?);
        }
    }
    Ok(records)
}
