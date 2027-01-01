use super::{AgentStartupClaim, AgentWorkClaimError, MongoSandboxStore};
use crate::store::{
    agent_inspection_park,
    agent_log_segments::admission::first_message::command_witness,
    agent_ownership,
    agent_worker_transaction::{
        owner_fence,
        startup_transaction::{self, Outcome},
    },
    agents, sandboxes,
};
use cma_core_store::{
    agent_worker_store::startup_claim::{AskedStartup, ReadClaimPark, StartupClaimSteps},
    agent_worker_transaction::startup_custody::starting_postimage,
};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::store::{AgentWorkClaimDetail as ClaimDetail, SandboxStoreError};
use layer2_core::AgentId;
use std::sync::OnceLock;

fn steps(store: &MongoSandboxStore) -> StartupClaimSteps<MongoSandboxStore> {
    let park: ReadClaimPark<MongoSandboxStore> = |store, row, agent, parent, lease, session| {
        Box::pin(agent_inspection_park::for_claim(
            store, row, agent, parent, lease, session,
        ))
    };
    StartupClaimSteps {
        read_agent: agents::read_agent,
        read_sandbox: sandboxes::read_sandbox,
        members: agent_ownership::MEMBERS,
        ended_member: agent_ownership::terminated_incarnation_filter,
        first_command: |store, row, agent, session| {
            Box::pin(command_witness(store, row, agent, session))
        },
        fence_owner: owner_fence(store),
        park: store.agent_inspection_parking.then_some(park),
        owner_fields: |store, id, fields| store.agent_work_owner_fields(id, fields),
    }
}

pub(super) async fn claim(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
    now: &str,
    retry_revision: Option<u64>,
) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
    let observed = OnceLock::new();
    let core = store.core();
    let steps = steps(store);
    let asked = AskedStartup {
        scope,
        candidate,
        now,
        retry_revision,
        observed: &observed,
    };
    let result = startup_transaction::run(
        store,
        scope.member_instance_id,
        "startup_claim",
        startup_transaction::cutoff(None),
        &(store, core, &steps, &asked),
        |&(store, core, steps, asked), transaction| {
            Box::pin(async move {
                let claim = core
                    .claim_startup((store, steps), asked, transaction.release())
                    .await?;
                let commit = claim.is_some();
                Ok((claim.map(Box::new), commit))
            })
        },
    )
    .await
    .map_err(AgentWorkClaimError::from)?;
    match result {
        Outcome::Settled(claim) => Ok(claim.map(|claim| *claim)),
        Outcome::Deadline => Err(startup_transaction::deadline_error().into()),
        Outcome::Exhausted(error) => Err(startup_transaction::driver_error(error).into()),
        Outcome::Unknown(Some(claim), error) => {
            let postimage = starting_postimage(&claim, &claim.lease).map_err(guard_error)?;
            let owned = store.agent_ownership.is_some();
            if core.confirm_starting_lease(postimage, owned).await? {
                Ok(Some(*claim))
            } else {
                Err(guard_error(error))
            }
        }
        Outcome::Unknown(None, error) => Err(guard_error(error)),
    }
}

fn guard_error(error: impl std::fmt::Display) -> AgentWorkClaimError {
    AgentWorkClaimError::with_detail(
        SandboxStoreError::Unavailable(error.to_string()),
        ClaimDetail::Read,
    )
}
