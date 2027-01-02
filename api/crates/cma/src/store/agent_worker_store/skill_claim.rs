//! Claim the pending skills of this store's Agents in Core Store.
use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use cma_core_store::{
    agent_inspection_park::settlement::AdmittedSession,
    agent_worker_store::skill_claim::{claim_skill, due::due_skills, AskedSkill, SkillClaimSteps},
};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use layer2_core::AgentId;

use crate::store::{
    agent_ownership::admission::{store_deadline, AdmittedOpenError},
    agent_worker_transaction::owner_fence,
    sandbox_mongo::MongoSandboxStore,
    sandboxes::read_sandbox,
};

// formal: no decision — Supply the process member and the application's store.
pub(super) async fn due(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    now: SystemTime,
    limit: u16,
    holds: &BTreeSet<AgentId>,
) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
    let local = store.agent_manager_instance();
    due_skills(store.core(), scope, local, now, limit, holds).await
}

// formal: no decision — Supply the session opener and the owner fence of this store.
pub(super) async fn claim(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
    now: SystemTime,
    lease_duration: Duration,
) -> Result<Option<Agent>, SandboxStoreError> {
    let steps = SkillClaimSteps {
        open: open_session,
        read_sandbox,
        create_owns_workspace: MongoSandboxStore::create_owns_workspace,
        fence_owner: owner_fence(store),
        owner_fields: |store: &MongoSandboxStore, id, fields| {
            store.agent_work_owner_fields(id, fields)
        },
    };
    let asked = AskedSkill {
        scope,
        candidate,
        local: store.agent_manager_instance(),
        now,
        lease_duration,
    };
    claim_skill(store.core(), (store.logs(), &steps), &asked).await
}

// formal: no decision — Open the admitted session of this member with the store's common refusals.
fn open_session<'a>(
    store: &'a MongoSandboxStore,
    member: Option<&'a str>,
) -> BoxFuture<'a, Result<AdmittedSession, SandboxStoreError>> {
    Box::pin(async move {
        store
            .open_admitted_session(member, store_deadline(), "skill_claim")
            .await
            .map_err(AdmittedOpenError::into_store)
    })
}
