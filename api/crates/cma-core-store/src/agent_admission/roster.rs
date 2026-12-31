//! Publish a created Sandbox together with its pinned Agents, so that no reader sees one without the other.
use cma_operation_runner::fenced_timeout::Confirmed;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{AgentAdmission, SandboxStoreError};
use mongodb::ClientSession;

use super::records::AdmissionReceipt;
use crate::{
    agent_admission_errors::ApplyError as AdmissionError,
    agent_log_segments::transaction_scope::TransactionScope, sandbox_transactions::ApplyError,
};

#[doc(hidden)]
pub mod rules;
use rules::{admits_roster, roster_refusal};

/// Write the Sandbox and its Workspaces on the caller's transaction.
pub type StageParent<B> =
    for<'a> fn(&'a B, &'a mut ClientSession) -> BoxFuture<'a, Result<Confirmed<()>, ApplyError>>;

/// Admit one pinned Agent on the same transaction.
pub type AdmitPinned<S> = for<'a, 's> fn(
    &'a S,
    &'a AgentAdmission,
    &'a mut TransactionScope<'s>,
)
    -> BoxFuture<'a, Result<AdmissionReceipt, AdmissionError>>;

/// Both parts of the publication. `B` is the body that its operation has prepared.
pub struct RosterSteps<S, B> {
    pub stage: StageParent<B>,
    pub admit_agent: AdmitPinned<S>,
}

/// The inner error is a refusal of the roster alone.
// formal: core — Write the Sandbox first, and then every pinned Agent in its order. | The application's writers | The first Agent that is refused ends the roster. Also decided by agent_admission::roster::rules::roster_refusal. | agent_admission::roster::rules::admits_roster
pub async fn publish<S, B>(
    store: &S,
    body: &B,
    steps: RosterSteps<S, B>,
    pinned: &[AgentAdmission],
    scope: &mut TransactionScope<'_>,
) -> Result<Result<Confirmed<()>, SandboxStoreError>, ApplyError> {
    let published = (steps.stage)(body, scope.session()).await?;
    if !admits_roster(&published) {
        return Ok(Ok(published));
    }
    for admission in pinned {
        if let Err(error) = (steps.admit_agent)(store, admission, scope).await {
            let refusal = roster_refusal(error, SandboxStoreError::Duplicate);
            return refusal.map(Err).map_err(ApplyError::Driver);
        }
    }
    Ok(Ok(published))
}
