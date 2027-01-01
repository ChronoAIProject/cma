//! Operator control after the shared CLI has verified migration authority and
//! schema inventory. No service-startup policy writes or automatic activation.
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{Client, Database};
use serde::Serialize;

use super::{
    writer_gate::{self, GateName, GateRecord, Policy},
    writer_transactions::rules::{commit_result, CommitResult},
    TransactionLogError,
};
use crate::transaction_terminal::{
    guarded::GuardedTerminal as _,
    publication::{commit_transaction, start_transaction},
};

pub mod command;
#[doc(hidden)]
pub mod rules;

#[derive(Debug, Serialize)]
pub struct Status {
    present: bool,
    enabled: bool,
    revision: i64,
    basis_points: u16,
    explicit_agents: usize,
    explicit_owners: usize,
    preparation_slots: usize,
}

impl Status {
    #[doc(hidden)]
    // formal: blocked — Count what the stored gate has. An absent gate is not enabled. | Stored gate record | Every count is the length of the stored list. | agent_log_gate_command::a_closed_gate_keeps_its_cohort
    pub fn from_gate(gate: Option<&GateRecord>) -> Self {
        Self {
            present: gate.is_some(),
            enabled: gate.is_some_and(|g| g.policy.enabled),
            revision: gate.map_or(0, |g| g.revision),
            basis_points: gate.map_or(0, |g| g.policy.basis_points),
            explicit_agents: gate.map_or(0, |g| g.policy.agents.len()),
            explicit_owners: gate.map_or(0, |g| g.policy.owners.len()),
            preparation_slots: gate.map_or(0, |g| g.slots.len()),
        }
    }
}

pub enum Action {
    Status,
    Replace {
        expected_revision: i64,
        policy: Policy,
    },
    Close {
        expected_revision: i64,
    },
}

/// The caller must have verified the existing operator authority before entry.
/// Schema/grants are installed through the shared migration runner, never here.
/// One attempt only: an unknown commit is not retried under a different revision.
// formal: core — Report a gate as changed only after its commit is known. | MongoDB driver | Read the gate and replace it at the expected revision in one guarded transaction. | agent_log_segments::writer_transactions::rules::commit_result
pub async fn execute(
    client: &Client,
    database: &Database,
    name: GateName,
    action: Action,
) -> Result<Status, SandboxStoreError> {
    let mut session = client.start_session().await.map_err(driver)?;
    start_transaction(&mut session).await.map_err(driver)?;
    let result = async {
        let current = writer_gate::read(database, name, &mut session).await?;
        let (expected_revision, policy) = match action {
            Action::Status => return Ok(Status::from_gate(current.as_ref())),
            Action::Replace {
                expected_revision,
                policy,
            } => (expected_revision, policy),
            Action::Close { expected_revision } => {
                (expected_revision, closed_policy(current.as_ref()))
            }
        };
        let next =
            writer_gate::replace(database, name, expected_revision, policy, &mut session).await?;
        Ok::<_, TransactionLogError>(Status::from_gate(Some(&next)))
    }
    .await;
    let status = match result {
        Ok(status) => status,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return Err(domain(error));
        }
    };
    match commit_result(commit_transaction(&mut session).await) {
        CommitResult::Stored => Ok(status),
        CommitResult::Unknown => Err(SandboxStoreError::Unavailable(
            "Agent log gate outcome is unknown; inspect durable status before another CAS".into(),
        )),
        CommitResult::Conflict => Err(SandboxStoreError::Conflict),
        CommitResult::Failed(error) => Err(driver(error)),
    }
}

/// Preserve the fixed cohort seed and finite accepted slot leases.
#[doc(hidden)]
// formal: blocked — Copy the stored policy, or the empty one, and disable it. | Stored gate record | Every other field is kept. | agent_log_gate_command::a_closed_gate_keeps_its_cohort
pub fn closed_policy(gate: Option<&GateRecord>) -> Policy {
    let mut policy = gate.map_or_else(Policy::default, |g| g.policy.clone());
    policy.enabled = false;
    policy
}

#[doc(hidden)]
// formal: blocked — Keep a domain refusal and hide the details of a driver error. | MongoDB driver error | The driver's text is not disclosed. | agent_log_gate_command::a_gate_command_keeps_every_domain_refusal
pub fn domain(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => driver(error),
    }
}

// formal: no decision — Report a driver error without its details.
fn driver(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent log gate control database operation failed".into())
}
