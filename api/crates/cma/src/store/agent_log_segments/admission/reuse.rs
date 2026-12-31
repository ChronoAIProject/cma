//! Give the reuse of an Agent the rows of this store, its Sandbox operation and its Trigger message.
use cma_core_store::agent_admission::reuse::{self, ReuseRequest, ReuseWork};
use layer2_core::sandbox::{store::AgentAdmission, Sandbox, SandboxReviveCause, Workspace};
use layer2_core::trigger_domain::Launch;

use super::first_message::{evidence_rows, reservation};
use super::parent::advance_parent_for_child;
use crate::store::agent_admission::ApplyError;
use crate::store::agent_admission_records::AdmissionReceipt;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::trigger_first_messages;

/// Lend the rows and both operations. A Sandbox is revived when its operation returns an event.
pub(super) async fn reuse_profile_agent(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    workspace: &Workspace,
    sandbox: &Sandbox,
    reuse_existing: bool,
    launch: Option<&Launch>,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<AdmissionReceipt>, ApplyError> {
    let work = ReuseWork {
        core: store.core(),
        evidence: evidence_rows(store),
        reservation: reservation(store),
        advance_sandbox: |store, admission, sandbox, workspace, scope| {
            let cause = SandboxReviveCause::TriggerLaunch;
            Box::pin(async move {
                advance_parent_for_child(store, admission, sandbox, workspace, cause, scope)
                    .await
                    .map(|(_, revival)| revival.is_some())
            })
        },
        attach_message: |store, launch, admission, agent, fence, session| {
            Box::pin(trigger_first_messages::attach(
                store, launch, admission, agent, fence, session,
            ))
        },
    };
    let request = ReuseRequest {
        admission,
        workspace,
        sandbox,
        requested: reuse_existing,
        launch,
    };
    reuse::reuse(work, request, scope).await
}
