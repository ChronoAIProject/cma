//! Serialize a rebuilt publication against its freshly verified parent revisions.
use super::startup_transaction::{self, Outcome};
use super::*;
use cma_core_store::agent_worker_transaction::{
    startup_custody::{
        rules::{custody_clock, CustodyClock},
        starting_postimage, StartupReads,
    },
    startup_parents::{self, rules::NamedReceiver, FenceOwner},
};
use cma_core_store::guarded::GuardedWriteError;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::AgentStartupClaim;

pub(in crate::store) async fn startup_custody(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    renew: Option<&ActiveOpLease>,
    recovery: bool,
) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
    let Some(clock) = custody_clock(claim.lease.op_kind, claim.lease.phase, recovery) else {
        return Ok(None);
    };
    let deadline = startup_transaction::cutoff(
        matches!(clock, CustodyClock::UntilDeadline).then_some(claim.lease.deadline_at_ms),
    );
    let core = store.core();
    let reads = startup_reads(store);
    let result = startup_transaction::run(
        store,
        &claim.lease.owner_member,
        "startup_custody",
        deadline,
        &(store, core, &reads, claim, renew, clock),
        |&(store, core, reads, claim, renew, clock), scope| {
            Box::pin(async move {
                let read = (store, reads);
                let lease = core
                    .read_or_renew_startup(read, claim, renew, clock, scope.release())
                    .await?;
                let commit = lease.is_some() && renew.is_some();
                Ok((lease, commit))
            })
        },
    )
    .await?;
    match result {
        Outcome::Settled(lease) => Ok(lease),
        Outcome::Deadline => Err(startup_transaction::deadline_error()),
        Outcome::Exhausted(error) => Err(startup_transaction::driver_error(error)),
        Outcome::Unknown(Some(lease), error) => {
            // Match the postimage of the original renewal, including its receiver epoch.
            let filter =
                starting_postimage(claim, &lease).map_err(startup_transaction::unavailable)?;
            let owned = store.agent_ownership.is_some();
            if core.confirm_starting_lease(filter, owned).await? {
                Ok(Some(lease))
            } else {
                Err(startup_transaction::unavailable(error))
            }
        }
        Outcome::Unknown(None, error) => Err(startup_transaction::unavailable(error)),
    }
}

/// How a transaction fences the owner of an Agent, while every Agent belongs to one instance.
/// How this store reads the rows of a startup and fences its receiver.
pub(super) fn startup_reads(store: &MongoSandboxStore) -> StartupReads<MongoSandboxStore> {
    StartupReads {
        read_agent,
        read_sandbox: crate::store::sandboxes::read_sandbox,
        same_record: crate::store::agent_log_segments::startup_failure::matches_startup_record,
        fence_owner: owner_fence(store),
    }
}

pub(in crate::store) fn owner_fence(
    store: &MongoSandboxStore,
) -> Option<FenceOwner<MongoSandboxStore>> {
    let fence: FenceOwner<MongoSandboxStore> =
        |store, token, session| Box::pin(fence_owner(store, token, session));
    store.agent_ownership.is_some().then_some(fence)
}

pub(in crate::store) async fn fence_startup_receiver(
    store: &MongoSandboxStore,
    agent: &layer2_core::AgentId,
    member: &str,
    epoch: Option<u64>,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    let asked = NamedReceiver {
        agent: agent.as_str(),
        member,
        epoch,
    };
    startup_parents::fence_startup_receiver(store, owner_fence(store), asked, session).await
}

/// Write the owner row of this token, and answer whether it still names the token.
async fn fence_owner(
    store: &MongoSandboxStore,
    token: &layer2_core::agent_ownership::OwnershipToken,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    use crate::store::agent_ownership::FenceError;
    let Some(ownership) = &store.agent_ownership else {
        return Ok(false);
    };
    match ownership.fence_transaction_typed(token, session).await {
        Ok(()) => Ok(true),
        Err(FenceError::Domain(SandboxStoreError::Conflict)) => Ok(false),
        Err(FenceError::Domain(error)) => Err(invalid_startup_custody(error)),
        Err(FenceError::Driver(error)) => Err(error.into()),
    }
}

fn invalid_startup_custody(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}
