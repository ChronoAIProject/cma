//! Append the log of a startup through the core store.
use super::*;
use cma_core_store::{
    agent_worker_transaction::startup_write::{append_startup, StartupAppend},
    guarded::{GuardedWriteError, TransitionOutcome},
};

// formal: no decision — Supply the log and the rows of this store.
pub(in crate::store) async fn write_startup_legacy(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    current: &Agent,
    next: &Agent,
    logs: &[AgentLogEntry],
    fields: Document,
    filter: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let append = StartupAppend {
        current,
        next,
        logs,
        fields,
        filter,
    };
    append_startup((store.logs(), store.core()), append, session).await
}
