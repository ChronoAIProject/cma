//! Revision-bound certificates read, carried and enabled through one application store.
use super::{
    prepare,
    stored_rules::{certificate_carry, readiness, required_grant, ClaimSide, Readiness},
    ActiveProof,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::{log_store::agent_database, Head, TransactionLogError};
use layer2_core::sandbox::{Agent, ConversationState};
use mongodb::{
    bson::{doc, Binary, Document},
    ClientSession, Database,
};
use std::future::Future;

// formal: core — Read the certificate for this Head from the Agent database. | MongoDB driver | Forward the original revision, session and snapshot mode to the measured certificate read. | agent_log_segments::active_proof::rules::signed_agent_revision
pub async fn read<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    agent_revision: u64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<Binary>, TransactionLogError> {
    prepare::read_database::<P>(
        &agent_database(store),
        head,
        agent_revision,
        session,
        snapshot,
    )
    .await
}

/// Advance a current certificate in the transaction that claims unchanged log
/// state. A missing or older certificate still takes the ordinary scan path.
// formal: core — Carry the original leaves from the current to the claimed Agent revision. | MongoDB driver and layer2_core Agent | Read and persist on the claiming session, and write nothing when the certificate is absent or older. | agent_log_segments::active_proof::stored_rules::certificate_carry
pub async fn carry_claim<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    current: &Agent,
    claimed: &Agent,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let Some(carry) = certificate_carry(
        store.active_log_proofs,
        ClaimSide {
            conversation: &current.conversation,
            revision: current.revision,
        },
        ClaimSide {
            conversation: &claimed.conversation,
            revision: claimed.revision,
        },
        <ConversationState as PartialEq>::eq,
    ) else {
        return Ok(());
    };
    if let Some(leaves) = read(store, head, carry.read_revision, session, false).await? {
        let proof = ActiveProof::new(head, carry.write_revision, leaves)?;
        proof.persist(&agent_database(store), session).await?;
    }
    Ok(())
}

/// `verify` is the shared effective-role check. `missing_indexes` is polled only after it accepts.
// formal: core — Refuse certificates without the exact grant or with an unmigrated schema. | MongoDB driver and the shared role check | Read the effective role first, then inspect the indexes, and keep the three original refusals. | agent_log_segments::active_proof::stored_rules::readiness
pub async fn require_ready<E>(
    enabled: bool,
    database: &Database,
    verify: fn(&Document, &str, &Document) -> Result<(), E>,
    missing_indexes: impl Future<Output = Result<Vec<(&'static str, Document)>, &'static str>>,
) -> Result<(), &'static str> {
    if matches!(readiness(enabled, None), Readiness::Ready) {
        return Ok(());
    }
    let status = database
        .run_command(doc! {"connectionStatus":1, "showPrivileges":true})
        .await
        .map_err(|_| "Agent log active proof authority unavailable")?;
    verify(&status, database.name(), &grant_document(database.name()))
        .map_err(|_| "Agent log active proof authority incomplete")?;
    let missing = missing_indexes.await?;
    match readiness(enabled, Some(missing.len())) {
        Readiness::Ready => Ok(()),
        Readiness::Inspect | Readiness::Migrate => {
            Err("Agent log active proof schema must be migrated")
        }
    }
}

#[doc(hidden)]
// formal: core — Encode the required grant as the role document the shared check reads. | BSON | Keep the original resource and action order. | agent_log_segments::active_proof::stored_rules::required_grant
pub fn grant_document(database: &str) -> Document {
    let grant = required_grant(database);
    doc! {"privileges":[{
        "resource":{"db":grant.database,"collection":grant.collection},
        "actions":grant.actions.to_vec(),
    }]}
}
