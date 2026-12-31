//! Explicit one-Agent preparation under the same snapshot and write fence.

use super::{head_readback, prepare, readback};
use crate::{
    agent_log_reader_rules::{active_proof_state, ActiveProofState},
    agent_log_segments::read_observation::ReadPort,
    agent_log_storage::{
        publication_admission::fingerprint, rollout_slots::rules::slot_fingerprint_matches,
    },
};
use futures_util::future::BoxFuture;
use mongodb::{Client, ClientSession, Database};

#[doc(hidden)]
#[path = "prepare_command_rules.rs"]
pub mod rules;
use rules::{permits_readback, CommitDisposition};

pub trait PrepareTransaction: Sync {
    fn start<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, mongodb::error::Result<()>>;
    fn abort<'a>(&'a self, session: &'a mut ClientSession) -> BoxFuture<'a, ()>;
    fn commit<'a>(&'a self, session: &'a mut ClientSession) -> BoxFuture<'a, CommitDisposition>;
}

// formal: no decision — Return the same public preparation refusal.
const fn unavailable() -> &'static str {
    "active log proof could not establish the original current head"
}

// formal: core — Prepare on one write transaction, then read back the exact certificate on a fresh snapshot. | MongoDB transaction, sessions and BSON | Abort a failed preparation, read back only after an admitted commit result, and compare the current Head and the original leaves on one fresh snapshot. | agent_log_segments::active_proof::prepare_command::rules::permits_readback
pub async fn prepare<P: ReadPort>(
    client: &Client,
    database: &Database,
    agent_id: &str,
    transaction: &impl PrepareTransaction,
) -> Result<i64, &'static str> {
    let mut session = client.start_session().await.map_err(|_| unavailable())?;
    transaction
        .start(&mut session)
        .await
        .map_err(|_| unavailable())?;
    let proof = match prepare::prepare_transaction::<P>(database, agent_id, &mut session).await {
        Ok(proof) => proof,
        Err(_) => {
            transaction.abort(&mut session).await;
            return Err(unavailable());
        }
    };
    if !permits_readback(transaction.commit(&mut session).await) {
        return Err(unavailable());
    }
    // A concurrent predecessor writer may have advanced the head. Report
    // success only if the exact proof is still current in one fresh snapshot.
    let mut snapshot = client
        .start_session()
        .snapshot(true)
        .await
        .map_err(|_| unavailable())?;
    let (agent, head) = prepare::read_current::<P>(database, agent_id, &mut snapshot, true)
        .await
        .map_err(|_| unavailable())?;
    let (same_scope, same_head) = readback::compare_heads(
        &proof.head().agent_id,
        head_readback(proof.head()),
        head_readback(&head),
    );
    let revision = super::rules::signed_agent_revision(agent.revision).ok_or_else(unavailable)?;
    if !matches!(
        active_proof_state(
            (proof.head().revision, proof.agent_revision()),
            (head.revision, revision),
            same_scope,
            same_head,
        ),
        ActiveProofState::Current
    ) {
        return Err(unavailable());
    }
    let observed =
        prepare::read_database::<P>(database, &head, agent.revision, &mut snapshot, true)
            .await
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
    if !slot_fingerprint_matches(&fingerprint(&observed), &fingerprint(proof.leaves())) {
        return Err(unavailable());
    }
    Ok(head.revision)
}
