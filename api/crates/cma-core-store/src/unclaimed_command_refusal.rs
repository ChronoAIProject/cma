//! Match the owner of an undispatched command and apply a guarded refusal.

use std::future::Future;

use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::bson::{doc, Document};

pub mod rules;

use cma_kit_mongo::signed;
use rules::{refusal_writes, RefusalWrite};

// formal: core — Encode the exact old signed command revision from the checked caller. | cma_kit_mongo::integer::signed_value
pub fn filter(command: &str, revision: u64) -> Result<Document, CommandLedgerError> {
    let revision = signed(revision, "command revision").map_err(|_| CommandLedgerError::Invalid)?;
    Ok(doc! {"_id": command, "revision": revision})
}

// formal: core — Fence the parent before publishing the refusal and releasing the budget. | unclaimed_command_refusal::rules::refusal_writes
pub async fn commit<P, E, F>(port: P, mut write: impl FnMut(P, RefusalWrite) -> F) -> Result<(), E>
where
    F: Future<Output = Result<P, E>>,
{
    let (parent, source, budget) = refusal_writes();
    let port = write(port, parent).await?;
    let port = write(port, source).await?;
    write(port, budget).await.map(|_| ())
}
