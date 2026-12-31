//! Give the reuse of an Agent the rows of this store, its Sandbox operation and its Trigger message.
use cma_core_store::agent_admission::reuse::ReuseWork;
use layer2_core::sandbox::SandboxReviveCause;

use super::first_message::{evidence_rows, reservation};
use super::parent::child_parent;
use crate::store::agent_log_segments::source_keys::CmaReadPort;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::trigger_first_messages;

/// Lend the rows and both operations. A Sandbox is revived when its operation returns an event.
pub(super) fn reuse_work(
    store: &MongoSandboxStore,
) -> ReuseWork<'_, MongoSandboxStore, CmaReadPort> {
    ReuseWork {
        core: store.core(),
        log: store.logs(),
        evidence: evidence_rows(store),
        reservation: reservation(store),
        advance_sandbox: |store, admission, sandbox, workspace, scope| {
            let cause = SandboxReviveCause::TriggerLaunch;
            Box::pin(async move {
                child_parent(store)
                    .advance(admission, sandbox, workspace, cause, scope)
                    .await
                    .map(|(_, revival)| revival.is_some())
            })
        },
        attach_message: |store, launch, admission, agent, fence, session| {
            Box::pin(trigger_first_messages::attach(
                store, launch, admission, agent, fence, session,
            ))
        },
    }
}
