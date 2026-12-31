//! Bind Core Store certificate preparation to the application's read accounting.

use super::CmaReadPort;
#[cfg(test)]
use super::{ActiveProof, COLLECTION};
#[cfg(test)]
use cma_core_store::agent_log_segments::active_proof::prepare as core_prepare;
use cma_core_store::agent_log_segments::active_proof::prepare_command;
use mongodb::{Client, Database};

pub(in crate::store) async fn prepare(
    client: &Client,
    database: &Database,
    agent_id: &str,
) -> Result<i64, &'static str> {
    prepare_command::prepare::<CmaReadPort>(client, database, agent_id).await
}

#[cfg(test)]
#[path = "prepare_tests.rs"]
mod tests;
