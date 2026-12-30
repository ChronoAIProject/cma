use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::conversation_admission::{
    enforce,
    rules::{
        commit_admission, execution_probe, fences_current, parent_authority, parent_read,
        ParentAuthority, ParentRead,
    },
};
use layer2_core::sandbox::agent_io::InterruptBindReject;
use layer2_core::sandbox::store::{
    validate_agent_conversation_admission, AgentConversationMutation, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentLogKind, AgentOperationDelivery, AgentOperationKind};
use mongodb::bson::doc;
use mongodb::ClientSession;

use super::super::sandbox_mongo::{signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::super::sandboxes::{read_sandbox, sandbox_replacement_fields};
use super::ApplyError;

pub(super) async fn require_current(
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    let settings = mutation
        .settings_fence
        .as_ref()
        .map(|fence| fence.require_current().is_ok());
    // Keep the checks in their original order and avoid later clocks once a fence refuses.
    let execution = if settings == Some(false) {
        None
    } else {
        mutation
            .execution_fence
            .as_ref()
            .map(|fence| fence.require_current().is_ok())
    };
    let trigger = if settings == Some(false) || execution == Some(false) {
        None
    } else {
        mutation
            .trigger_execution_fence
            .as_ref()
            .map(|fence| fence.require_current().is_ok())
    };
    let current = fences_current(settings, execution, trigger);
    let claimed = mutation.command_claim.is_some();
    let dispatches_prompt = matches!(
        mutation.agent_logs.first(),
        Some(AgentLogKind::OperationDeliveryChanged {
            operation: AgentOperationKind::SendMessage,
            state: AgentOperationDelivery::DispatchFenced,
            ..
        })
    );
    // The member fence may have been written long before this commit. Keep
    // an unstarted prompt retryable instead of publishing an uncertain send.
    let can_start_prompt = if current && claimed && dispatches_prompt {
        layer2_core::agent_ownership::execution_authority().map(|owner| owner.can_start_prompt())
    } else {
        None
    };
    enforce(
        commit_admission(current, claimed, dispatches_prompt, can_start_prompt),
        || InterruptBindReject::Authorization.record(),
        || async move {
            let _ = session.abort_guarded().await;
        },
    )
    .await
}

pub(super) async fn validate_and_fence(
    store: &MongoSandboxStore,
    current: &Agent,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    use super::super::resource_access::{read_execution_snapshot, ReadError};

    let execution_snapshot = if let Some(fence) = execution_probe(
        mutation.execution_fence.as_ref(),
        mutation.admission_guard.is_some(),
    ) {
        match read_execution_snapshot(store, &fence.target(), session).await {
            Ok(snapshot) => Some(snapshot),
            Err(ReadError::Domain(_)) => None,
            Err(ReadError::Driver(error)) => return Err(ApplyError::Driver(error)),
        }
    } else {
        None
    };
    let parent = match parent_read(
        mutation
            .admission_guard
            .as_ref()
            .map(|guard| guard.sandbox_id.as_str()),
        execution_snapshot.as_ref().map(|snapshot| {
            (
                snapshot.lineage.sandbox.id.as_str(),
                &snapshot.lineage.sandbox,
            )
        }),
    ) {
        ParentRead::Reuse(parent) => Some(parent.clone()),
        // Preserve the direct parent's missing or corrupt result on a rejected lineage.
        ParentRead::Read(guard_id) => store
            .sandboxes
            .find_one(doc! { "_id": guard_id })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .as_ref()
            .map(read_sandbox)
            .transpose()
            .map_err(ApplyError::Domain)?,
        ParentRead::Absent => None,
    };
    validate_agent_conversation_admission(current, parent.as_ref(), mutation)
        .inspect_err(|_| InterruptBindReject::ParentFence.record())
        .map_err(ApplyError::Domain)?;
    let Some(mut parent) = parent else {
        return Ok(());
    };
    match parent_authority(
        mutation.settings_fence.as_ref(),
        mutation.execution_fence.as_ref(),
        mutation.command_claim.is_some(),
        mutation.trigger_execution_fence.is_some(),
    ) {
        ParentAuthority::Settings(fence) => {
            let snapshot = read_execution_snapshot(store, fence.target(), session)
                .await
                .map_err(|error| match error {
                    ReadError::Driver(error) => ApplyError::Driver(error),
                    ReadError::Domain(_) => ApplyError::Domain(SandboxStoreError::Conflict),
                })?;
            fence
                .validate_snapshot(&snapshot)
                .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
        }
        ParentAuthority::Execution(fence) => {
            store
                .bindings
                .conversation_authority(fence.binding_authority(), session)
                .await
                .map_err(ApplyError::from)
                .inspect_err(|error| {
                    if matches!(error, ApplyError::Domain(_)) {
                        InterruptBindReject::Authorization.record();
                    }
                })?;
            let snapshot = execution_snapshot.ok_or_else(|| {
                InterruptBindReject::Authorization.record();
                ApplyError::Domain(SandboxStoreError::Conflict)
            })?;
            fence
                .validate_snapshot(&snapshot)
                .inspect_err(|_| InterruptBindReject::Authorization.record())
                .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
        }
        ParentAuthority::PersonalOwner => {
            let policy = store
                .resource_policies
                .find_one(doc! { "_id": parent.id.as_str() })
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if let Some(document) = policy {
                let personal = super::super::resource_access::read_inventory_policy(&document)
                    .and_then(|policy| policy.personal_owner_of(&parent))
                    .map_err(|error| {
                        ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
                    })?;
                if !personal {
                    InterruptBindReject::Authorization.record();
                    return Err(ApplyError::Domain(SandboxStoreError::Conflict));
                }
            }
        }
        ParentAuthority::None => {}
    }
    let expected_revision = parent.revision;
    let mut fields = None;
    if parent
        .cancel_recovery_pause(&mutation.appended_at)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?
    {
        fields = Some(sandbox_replacement_fields(&parent).map_err(ApplyError::Domain)?);
    }
    // A real parent write serializes phase/owner-kind checks with maintenance,
    // lifecycle and resource-policy commits (including an absent sidecar).
    let locked = crate::store::work_lease_update::with_fence(
        &store.sandboxes,
        doc! {
            "_id": parent.id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": signed(expected_revision, "Agent admission Sandbox revision")
                .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        },
        fields,
        "agent_conversation_admission_fence",
        session,
    )
    .await
    .map_err(ApplyError::Driver)?;
    if locked.matched_count == 1 {
        crate::store::sandbox_usage::save::record_saved(store, session, &parent, expected_revision)
            .await
            .map_err(|error| match error {
                crate::store::sandbox_events::TransactionEventError::Domain(error) => {
                    ApplyError::Domain(error)
                }
                crate::store::sandbox_events::TransactionEventError::Driver(error) => {
                    ApplyError::Driver(error)
                }
            })?;
        Ok(())
    } else {
        InterruptBindReject::ParentFence.record();
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

pub(super) async fn require_current_replay(
    store: &MongoSandboxStore,
    id: &layer2_core::ids::AgentId,
    authority: Option<super::publication::ReplayAuthority<'_>>,
    owner: Option<&layer2_core::agent_ownership::OwnershipToken>,
    next: &layer2_core::sandbox::store::AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    use crate::store::agent_log_segments::{
        conversation as scoped, transaction_scope::TransactionScope,
    };
    use crate::store::agent_ownership::{
        admission::{store_deadline, AdmittedOpenError},
        FenceError,
    };
    use crate::store::agents::read_agent;
    use crate::store::sandbox_mongo::{is_transient, TRANSACTION_ATTEMPTS};
    use crate::store::transaction_terminal::with_member_permit;

    if authority.is_none() && store.agent_ownership.is_none() {
        return Ok(());
    }
    let member = owner
        .map(|owner| owner.instance_id.clone())
        .or_else(|| store.admitted_owner_member(id));
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut last_transient = None;
    for attempt in 0..TRANSACTION_ATTEMPTS {
        super::contention::backoff(attempt).await;
        let (mut session, admission) = match store
            .open_admitted_session(
                member.as_deref(),
                store_deadline(),
                "agent_checkpoint_replay",
            )
            .await
        {
            Ok(opened) => opened,
            Err(AdmittedOpenError::Timeout) => {
                return Err(SandboxStoreError::Unavailable(
                    "member write admission deadline exceeded".into(),
                ));
            }
            Err(AdmittedOpenError::Driver(error)) if is_transient(&error) => {
                last_transient = Some(error.to_string());
                continue;
            }
            Err(AdmittedOpenError::Driver(error)) => return Err(unavailable(error)),
        };
        let outcome = with_member_permit(admission, async {
            let mut scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    return Ok(false);
                }
                Err(error) => return Err(unavailable(error)),
            };
            let result = async {
                match scoped::fence_checkpoint_writer(store, id, owner, &mut scope).await {
                    Ok(()) => {}
                    Err(FenceError::Driver(error)) if is_transient(&error) => {
                        last_transient = Some(error.to_string());
                        return Ok(false);
                    }
                    Err(error) => return Err(error.into_store()),
                }
                if let Some(authority) = authority {
                    let row = match scope
                        .find_one(&store.agents, doc! {"_id": id.as_str()})
                        .await
                    {
                        Ok(Some(row)) => row,
                        Ok(None) => return Err(SandboxStoreError::NotFound),
                        Err(error) if is_transient(&error) => {
                            last_transient = Some(error.to_string());
                            return Ok(false);
                        }
                        Err(error) => return Err(unavailable(error)),
                    };
                    let actual = read_agent(&row)?;
                    let saved =
                        super::checkpoint::read(&row)?.ok_or(SandboxStoreError::Conflict)?;
                    super::publication::require_checkpoint_replay(
                        authority, &actual, &row, &saved, next,
                    )?;
                    super::publication::replay_at_anchor(
                        Some(&saved),
                        next,
                        authority.repair_anchor,
                    )?
                    .ok_or(SandboxStoreError::Conflict)?;
                }
                Ok(true)
            }
            .await;
            // This transaction only checks authority. Its fence writes need no publication.
            let _ = scope.release().abort_guarded().await;
            result
        })
        .await?;
        if outcome {
            return Ok(());
        }
    }
    Err(super::contention::exhausted(last_transient))
}
