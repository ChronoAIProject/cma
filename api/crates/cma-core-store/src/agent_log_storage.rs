//! Database-handle operations for retained Agent log and audit evidence.

use futures_util::TryStreamExt;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection, Database,
};

use crate::agent_log_segments::{EVIDENCE, HEADS, PROJECTIONS};

/// Read retained per-Agent evidence in the supplied session.
pub async fn retention_required(
    agents: &Collection<Document>,
    sidecars: &[&str],
    global_policy: &str,
    collection: impl Fn(&str) -> Collection<Document>,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    // Check the original aggregate as well as the query projection. Damaged
    // projection fields must not erase the only retained ownership lineage.
    let mut cursor = agents
        .find(doc! {"$or":[
            {"sandbox_id":sandbox_id},{"record.sandbox_id":sandbox_id},
        ]})
        .projection(doc! {"_id":1,"document_schema_version":1,
        "agent_log_format":1,"agent_log_incarnation":1,"agent_log_head_revision":1})
        .batch_size(16)
        .session(&mut *session)
        .await?;
    loop {
        let next = cursor.stream(&mut *session).try_next().await?;
        let Some(row) = next else {
            break;
        };
        // Existing legacy purge includes pre-envelope records. Preserve that
        // behavior only in the absence of every segment marker and sidecar.
        if !matches!(
            row.get("document_schema_version"),
            None | Some(Bson::Int32(1) | Bson::Int64(1))
        ) || [
            "agent_log_format",
            "agent_log_incarnation",
            "agent_log_head_revision",
        ]
        .iter()
        .any(|key| row.contains_key(*key))
        {
            return Ok(true);
        }
        let Ok(agent_id) = row.get_str("_id") else {
            return Ok(true);
        };
        // Markers can be damaged independently of retained sidecars. Retain
        // even an apparently legacy Agent when any new-format evidence exists.
        for name in sidecars {
            if *name == global_policy {
                // Global rollout policy is not a per-Agent retained sidecar.
                continue;
            }
            let sidecar = collection(name);
            let field = if matches!(*name, HEADS | PROJECTIONS) {
                "_id"
            } else {
                "agent_id"
            };
            let filter = doc! {field:agent_id};
            if sidecar
                .find_one(filter)
                .projection(doc! {"_id":1})
                .session(&mut *session)
                .await?
                .is_some()
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Write a bounded audit batch in the caller's session after its progress fence.
pub async fn write_audit_evidence(
    database: &Database,
    updates: Vec<Document>,
    session: &mut ClientSession,
) -> mongodb::error::Result<Document> {
    database
        .run_command(doc! {"update":EVIDENCE, "updates":updates,"ordered":true})
        .session(session)
        .await
}

/// Parse the update receipt before letting the enclosing transaction commit.
pub fn require_complete_audit_batch(
    reply: &Document,
    expected: usize,
) -> Result<(), SandboxStoreError> {
    let complete = match reply.get("n") {
        Some(Bson::Int32(n)) => i64::from(*n),
        Some(Bson::Int64(n)) => *n,
        _ => -1,
    } == expected as i64;
    let no_errors = match reply.get("writeErrors") {
        None => true,
        Some(Bson::Array(errors)) => errors.is_empty(),
        _ => false,
    };
    if !complete || !no_errors || reply.contains_key("writeConcernError") {
        return Err(SandboxStoreError::Unavailable(
            "Audit evidence batch was not fully acknowledged; resume the same audit ID".into(),
        ));
    }
    Ok(())
}
