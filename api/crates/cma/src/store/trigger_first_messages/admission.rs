use layer2_core::sandbox::agent_io::TriggerFirstMessagePolicy as _;
use super::*;
use crate::store::agent_admission::ApplyError;
use crate::store::agent_log_segments::admission::first_message::{
    command_error, command_ids_at, startup_lease,
};
use crate::store::agents::startup_operation_id;
use cma_am_mongo_primitives::guarded::{GuardedWriteError, TransitionOutcome};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::admission::AdmissionCause;
use layer2_core::resource_access::{ResourceOwner, ResourcePolicyFence};
use layer2_core::sandbox::agent_io::CommandReservationResult;
use layer2_core::sandbox::store::AgentAdmission;
use layer2_core::trigger_domain::Launch;

/// Shares the Agent creation/reuse transaction, after its aggregate is written.
pub(in crate::store) async fn attach(
    store: &MongoSandboxStore,
    launch: Option<&Launch>,
    admission: &AgentAdmission,
    agent: &mut Agent,
    startup_fence: Option<u64>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    if agent.conversation.first_message.is_none() {
        return Ok(());
    }
    if agent
        .conversation
        .first_message
        .as_ref()
        .is_some_and(|first| first.common_binding.is_some())
    {
        return require_command_receipt(store, agent, session)
            .await
            .map_err(ApplyError::Domain);
    }
    let parent = store
        .sandboxes
        .find_one(doc! {"_id":agent.sandbox_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(super::super::sandboxes::read_sandbox)
        .transpose()
        .map_err(ApplyError::Domain)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let policy = store
        .resource_policies
        .find_one(doc! {"_id":parent.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(super::super::resource_access::read_inventory_policy)
        .transpose()
        .map_err(corrupt)?;
    let owner = policy.as_ref().map_or_else(
        || ResourceOwner::Person {
            subject: parent.owner.clone(),
        },
        |policy| policy.owner.clone(),
    );
    let fence = ResourcePolicyFence {
        sandbox_id: parent.id.clone(),
        sandbox_created_at: parent.created_at.clone(),
        policy_revision: policy.as_ref().map_or(0, |policy| policy.revision),
    };
    let startup = startup_lease(store, agent, session).await?;
    if startup.as_ref().map(|lease| lease.op_fence) != startup_fence {
        return Err(conflict());
    }
    let operation_id = startup.as_ref().map_or_else(
        || startup_operation_id(&admission.origin, &admission.owner, &admission.creation_key),
        |lease| lease.op_id.clone(),
    );
    let ids = command_ids_at(
        &operation_id,
        startup
            .as_ref()
            .map_or(1, |lease| lease.originating_fence()),
        agent,
    );
    let (mut binding, request) = match launch {
        Some(launch) => TriggerFirstMessageBinding::prepare(
            launch, admission, agent, &parent, fence, owner, ids,
        ),
        None => TriggerFirstMessageBinding::prepare_onboarding(
            admission, agent, &parent, fence, owner, ids,
        ),
    }
    .map_err(corrupt)?;
    let cause = AdmissionCause::Continuation;
    let accepted = if startup_fence.is_some() {
        Box::pin(store.reserve_startup(session, &request, cause)).await
    } else {
        Box::pin(super::super::agent_commands::reserve::apply_with_cause(
            store, &request, cause, session,
        ))
        .await
    }
    .map_err(command_error)?;
    let CommandReservationResult::Created(command) = accepted else {
        return Err(conflict());
    };
    binding.bind_receipt(&command).map_err(corrupt)?;
    collection(store)
        .insert_one(document(&binding).map_err(ApplyError::Domain)?)
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let update = doc! {"$set": {FIELD: record_bson(&binding).map_err(corrupt)?}};
    if let Some(fence) = startup_fence {
        let written = guarded_update!(
            &store.agents,
            session,
            agent.id.as_str(),
            fence,
            "starting",
            update
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
            GuardedWriteError::Invalid(error) => corrupt(error),
        })?;
        if written != TransitionOutcome::Applied {
            return Err(conflict());
        }
    } else {
        let revision = i64::try_from(agent.revision).map_err(corrupt)?;
        let written = store
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str(), "revision": revision, FIELD: {"$exists": false}},
                update,
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if written.matched_count != 1 {
            return Err(conflict());
        }
    }
    if let Some((launch, protocol)) = launch.and_then(|launch| {
        launch
            .input_protocol
            .as_ref()
            .map(|protocol| (launch, protocol))
    }) {
        let launches = super::super::durability::majority_collection::<Document>(
            &store.client.database(&store.agents.namespace().db),
            "trigger_launches",
        );
        let revision = super::super::sandbox_mongo::signed(launch.revision, "Launch revision")
            .map_err(corrupt)?;
        let next_revision = revision.checked_add(1).ok_or_else(conflict)?;
        let changed = launches.update_one(doc! {"_id":launch.id.as_str(), "revision":revision, "trigger_input_binding_sha256":{"$exists":false},
        "trigger_input_protocol":record_bson(protocol).map_err(corrupt)?},
        doc! {"$set":{"trigger_input_binding_sha256":binding.digest().map_err(corrupt)?,
            "revision":next_revision,"record.revision":next_revision}})
        .session(&mut *session).await.map_err(ApplyError::Driver)?;
        if changed.matched_count != 1 {
            return Err(conflict());
        }
    }
    agent
        .conversation
        .first_message
        .as_mut()
        .ok_or_else(conflict)?
        .common_binding = Some(binding);
    Ok(())
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}
