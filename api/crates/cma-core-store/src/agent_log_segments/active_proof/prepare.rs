//! Single-session preparation of an original active log certificate.
use super::{decode_optional, rules::signed_agent_revision, ActiveProof};
use crate::{
    agent_log_segments::{corrupt, read_observation::ReadPort, Head, TransactionLogError},
    agent_log_storage::ACTIVE_PROOFS,
    stale_turns::proof_budget::find_with_proof_budget,
};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::Agent;
use mongodb::{
    bson::{doc, Binary, Document},
    ClientSession, Database,
};
use std::marker::PhantomData;

// formal: core — Reject out-of-range revisions before the measured certificate read. | MongoDB driver | Preserve the caller session and snapshot flag and decode the selected row. | agent_log_segments::active_proof::rules::signed_agent_revision
pub async fn read_database<P: ReadPort>(
    database: &Database,
    head: &Head,
    agent_revision: u64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<Binary>, TransactionLogError> {
    signed_agent_revision(agent_revision).ok_or_else(corrupt)?;
    let rows = majority_collection::<Document>(database, ACTIVE_PROOFS);
    let query = find_with_proof_budget(&rows, doc! {"_id": &head.agent_id}, session, snapshot);
    let row = P::measure_segmented_point(query)
        .await
        .map_err(TransactionLogError::Driver)?;
    decode_optional(row, head, agent_revision)
}

// formal: core — Prepare the exact active certificate on the supplied MongoDB transaction. | MongoDB driver | Forward the database, session and requested Agent to the recorded preparation path. | agent_log_segments::active_proof::prepare::rules::prepared_leaves
pub async fn prepare_transaction<P: ReadPort>(
    database: &Database,
    agent_id: &str,
    session: &mut ClientSession,
) -> Result<ActiveProof, TransactionLogError> {
    let mut store = transaction::MongoPreparation {
        database,
        session,
        read_port: PhantomData::<P>,
    };
    transaction::prepare_with_store(&mut store, agent_id).await
}

// formal: core — Apply the Head and Agent fences before upserting on the same transaction. | MongoDB driver | Forward the original Agent, proof, database and session to the checked publication path. | agent_log_reader_rules::active_proof_write_confirmed
pub async fn publish_prepared(
    database: &Database,
    agent: &Agent,
    proof: &ActiveProof,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let mut store = publication::MongoPublication { database, session };
    publication::publish_with_store(&mut store, agent, proof).await
}

// formal: core — Bind the Agent, Head, projection and preceding seal in the same snapshot. | MongoDB driver | Use the supplied database, session and snapshot for the ordered captured-state reads. | agent_log_segments::active_proof::prepare::rules::preceding_ordinal
pub async fn current<P: ReadPort>(
    database: &Database,
    agent_id: &str,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(Agent, Head), TransactionLogError> {
    let mut store = current::MongoCurrent {
        database,
        session,
        snapshot,
        read_port: PhantomData::<P>,
    };
    current::current_with_store(&mut store, agent_id).await
}

// formal: core — Certify the original source rows and exact terminal byte count. | MongoDB driver | Pass the exact Agent, Head and caller session through the bounded scan. | active_proof::prepare::rules::active_certificate_tail_row_rule, agent_log_reader_rules::captured_active_tail_complete
pub async fn scan(
    database: &Database,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
) -> Result<Binary, TransactionLogError> {
    tail::scan_database(database, agent, head, session).await
}

pub mod current;
pub mod publication;
pub mod rules;
pub mod tail;
pub mod transaction;
