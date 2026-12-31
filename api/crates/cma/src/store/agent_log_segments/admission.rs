//! Bind the creation of an Agent to this application.
//! Nothing that is lent here starts, commits or aborts a transaction.
use super::transaction_scope::TransactionScope;
use crate::store::{
    agent_admission::{attribution, classify_agent_insert, trigger_protocol, ApplyError},
    agent_admission_records::{replay_in_transaction, AdmissionReceipt},
    agent_lifecycle_operations, agent_provenance, budget, native_prepared, profile_pin_admission,
    resource_access::ReadError,
    sandbox_mongo::MongoSandboxStore,
    sandboxes::read_sandbox,
    shared_child_capacity::{self, CapacityError},
    trigger_definitions,
};
use cma_core_store::agent_admission::creation::{
    self, AdmissionGates, CreationRequest, CreationSteps, CreationWork, LifecycleClaim,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::store::{AgentAdmission, SandboxStoreError},
    trigger_domain::LaunchInitiation,
};
use mongodb::Database;

pub(in crate::store) mod first_message;
mod parent;
pub(in crate::store) mod replay;
mod reuse;
use parent::child_parent;
use reuse::reuse_work;

#[cfg(test)]
pub(in crate::store) async fn apply(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    reuse_existing: bool,
    initiation: Option<&LaunchInitiation>,
    scope: &mut TransactionScope<'_>,
) -> Result<AdmissionReceipt, ApplyError> {
    apply_catalogue(
        store,
        admission,
        reuse_existing,
        false,
        initiation,
        None,
        scope,
    )
    .await
}

// formal: no decision — Lend the steps of this store to the creation of an Agent.
pub(in crate::store) async fn apply_catalogue(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    reuse_existing: bool,
    catalogue: bool,
    initiation: Option<&LaunchInitiation>,
    lifecycle_token: Option<&str>,
    scope: &mut TransactionScope<'_>,
) -> Result<AdmissionReceipt, ApplyError> {
    let work = CreationWork {
        gates: gates(),
        read_sandbox,
        reuse: reuse_work(store),
        steps: steps(),
        parent: child_parent(store),
        reservation: first_message::reservation(store),
    };
    let request = CreationRequest {
        admission,
        reuse_existing,
        catalogue,
        initiation,
        lifecycle_token,
    };
    creation::create(work, request, scope).await
}

// formal: no decision — Admit a pinned Agent of the catalogue on the transaction of its Sandbox.
pub(in crate::store) fn admit_pinned<'a>(
    store: &'a MongoSandboxStore,
    admission: &'a AgentAdmission,
    scope: &'a mut TransactionScope<'_>,
) -> BoxFuture<'a, Result<AdmissionReceipt, ApplyError>> {
    Box::pin(apply_catalogue(
        store, admission, false, true, None, None, scope,
    ))
}

/// The database that holds the rows of the admission.
fn database(store: &MongoSandboxStore) -> Database {
    store.client.database(&store.agents.namespace().db)
}

// formal: no decision — Lend the claims that a request must hold.
fn gates() -> AdmissionGates<MongoSandboxStore> {
    AdmissionGates {
        admit_binding: |store, admission, session| {
            Box::pin(async move {
                let admitted = store.bindings.admit_agent(admission, session).await;
                admitted.map_err(ApplyError::from)
            })
        },
        read_launch: |store, admission, session| {
            Box::pin(trigger_protocol::selected(store, admission, session))
        },
        replay: |store, admission, session| {
            Box::pin(replay_in_transaction(store, admission, session))
        },
        fence_initiation: |store, admission, initiation, session| {
            Box::pin(attribution::fence_initiation(
                store, admission, initiation, session,
            ))
        },
        seal_claim: |store, claim, session| {
            Box::pin(async move {
                let LifecycleClaim {
                    owner,
                    operation,
                    token,
                } = claim;
                agent_lifecycle_operations::seal_child_admission(
                    &database(store),
                    owner,
                    operation,
                    token,
                    session,
                )
                .await
                .map_err(ApplyError::Driver)
            })
        },
        fence_publisher: |store, launch, session| {
            Box::pin(async move {
                trigger_definitions::fence_new_agent_publisher(&database(store), launch, session)
                    .await
                    .map_err(ApplyError::Driver)
            })
        },
    }
}

// formal: no decision — Lend the budget, the profile, the free place, the prepared Agent and its record.
fn steps() -> CreationSteps<MongoSandboxStore> {
    CreationSteps {
        require_budget: |store, cause, session| {
            Box::pin(async move {
                budget::require_open(store, budget::now_seconds(), cause, session)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        profile_is_pinned: |store, admission, session| {
            Box::pin(async move {
                let profile = &admission.profile;
                profile_pin_admission::agent(
                    &database(store),
                    profile.id.as_str(),
                    profile.revision,
                    Some(&profile.digest),
                    session,
                )
                .await
                .map_err(ApplyError::Driver)
            })
        },
        require_frozen_profile: |store, admission, sandbox, workspace, session| {
            Box::pin(async move {
                profile_pin_admission::frozen::agent(
                    &database(store),
                    admission,
                    sandbox,
                    workspace,
                    session,
                )
                .await
                .map_err(ApplyError::Driver)?
                .require()
                .map_err(ApplyError::Domain)
            })
        },
        count_agents: |store, _, sandbox, workspace, session| {
            Box::pin(async move {
                shared_child_capacity::agents(store, &sandbox.id, &workspace.id, session)
                    .await
                    .map_err(capacity_error)
            })
        },
        take_prepared: |store, admission, sandbox, workspace, session| {
            Box::pin(async move {
                native_prepared::adopt_agent(store, sandbox, workspace, admission, session)
                    .await
                    .map_err(ApplyError::Domain)
            })
        },
        record_provenance: |store, created, session| {
            Box::pin(async move {
                agent_provenance::record_creation(
                    store,
                    created.admission,
                    created.agent,
                    created.sandbox,
                    created.initiation,
                    session,
                )
                .await
                .map_err(provenance_error)
            })
        },
    }
}

/// Keep the category of a refused count.
fn capacity_error(error: CapacityError) -> ApplyError {
    match error {
        CapacityError::Domain(error) => ApplyError::Domain(error),
        CapacityError::Driver(error) => ApplyError::Driver(error),
    }
}

/// A policy that cannot be read is damage. A driver error is the one of the insert.
fn provenance_error(error: ReadError) -> ApplyError {
    match error {
        ReadError::Driver(error) => classify_agent_insert(error),
        ReadError::Domain(error) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
        }
    }
}

use cma_core_store::guarded::GuardedWriteError;

pub(in crate::store) async fn startup_source(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
    proof: &layer2_core::sandbox::store::AgentStartupReady,
    scope: &mut TransactionScope<'_>,
) -> Result<
    crate::store::agent_worker_transaction::prepared_open_ready::StartupSource,
    GuardedWriteError,
> {
    crate::store::agent_worker_transaction::prepared_open_ready::verify_startup_source(
        store,
        claim,
        proof,
        scope.session(),
    )
    .await
}

pub(in crate::store) async fn finish_startup(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
    worktree: &layer2_core::sandbox::Worktree,
    tree: &layer2_core::sandbox::Worktree,
    next: &layer2_core::sandbox::Agent,
    at: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<layer2_core::sandbox::store::AgentStartupPublication, GuardedWriteError> {
    crate::store::agent_worker_transaction::prepared_replay::finish_startup(
        store,
        claim,
        worktree,
        tree,
        next,
        at,
        scope.session(),
    )
    .await
}

pub(in crate::store) async fn write_startup_legacy(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    current: &layer2_core::sandbox::Agent,
    next: &layer2_core::sandbox::Agent,
    logs: &[layer2_core::sandbox::AgentLogEntry; 2],
    fields: mongodb::bson::Document,
    filter: mongodb::bson::Document,
) -> Result<cma_core_store::guarded::TransitionOutcome, GuardedWriteError> {
    crate::store::agent_worker_transaction::segmented::write_startup_legacy(
        store,
        scope.session(),
        current,
        next,
        logs,
        fields,
        filter,
    )
    .await
}
