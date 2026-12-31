use crate::store::transaction_terminal::GuardedTerminal as _;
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
    if mutation
        .settings_fence
        .as_ref()
        .is_some_and(|fence| fence.require_current().is_err())
        || mutation
            .execution_fence
            .as_ref()
            .is_some_and(|fence| fence.require_current().is_err())
        || mutation
            .trigger_execution_fence
            .as_ref()
            .is_some_and(|fence| fence.require_current().is_err())
    {
        InterruptBindReject::Authorization.record();
        let _ = session.abort_guarded().await;
        return Err(SandboxStoreError::Conflict);
    }
    // The member fence may have been written long before this commit. Keep
    // an unstarted prompt retryable instead of publishing an uncertain send.
    if mutation.command_claim.is_some()
        && matches!(
            mutation.agent_logs.first(),
            Some(AgentLogKind::OperationDeliveryChanged {
                operation: AgentOperationKind::SendMessage,
                state: AgentOperationDelivery::DispatchFenced,
                ..
            })
        )
        && layer2_core::agent_ownership::execution_authority()
            .is_some_and(|owner| !owner.can_start_prompt())
    {
        let _ = session.abort_guarded().await;
        return Err(SandboxStoreError::Unavailable(
            "prompt dispatch requires a renewed lease".into(),
        ));
    }
    Ok(())
}

pub(super) async fn validate_and_fence(
    store: &MongoSandboxStore,
    current: &Agent,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    use super::super::resource_access::{read_execution_snapshot, ReadError};

    let execution_snapshot = match (&mutation.execution_fence, &mutation.admission_guard) {
        (Some(fence), Some(_)) => {
            match read_execution_snapshot(store, &fence.target(), session).await {
                Ok(snapshot) => Some(snapshot),
                Err(ReadError::Domain(_)) => None,
                Err(ReadError::Driver(error)) => return Err(ApplyError::Driver(error)),
            }
        }
        _ => None,
    };
    let parent = match (&execution_snapshot, &mutation.admission_guard) {
        (Some(snapshot), Some(guard)) if snapshot.lineage.sandbox.id == guard.sandbox_id => {
            Some(snapshot.lineage.sandbox.clone())
        }
        // Preserve the direct parent's missing or corrupt result on a rejected lineage.
        (_, Some(guard)) => store
            .sandboxes
            .find_one(doc! { "_id": guard.sandbox_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .as_ref()
            .map(read_sandbox)
            .transpose()
            .map_err(ApplyError::Domain)?,
        (_, None) => None,
    };
    validate_agent_conversation_admission(current, parent.as_ref(), mutation)
        .inspect_err(|_| InterruptBindReject::ParentFence.record())
        .map_err(ApplyError::Domain)?;
    let Some(mut parent) = parent else {
        return Ok(());
    };
    if let Some(fence) = &mutation.settings_fence {
        let snapshot = read_execution_snapshot(store, fence.target(), session)
            .await
            .map_err(|error| match error {
                ReadError::Driver(error) => ApplyError::Driver(error),
                ReadError::Domain(_) => ApplyError::Domain(SandboxStoreError::Conflict),
            })?;
        fence
            .validate_snapshot(&snapshot)
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    } else if let Some(fence) = &mutation.execution_fence {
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
    } else if mutation.command_claim.is_some() && mutation.trigger_execution_fence.is_none() {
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
    if mutation.command_claim.is_none()
        && !mutation
            .agent
            .conversation
            .operation
            .as_ref()
            .is_some_and(|op| {
                op.intent.kind() == AgentOperationKind::Interrupt
                    && matches!(
                        mutation.agent_logs.as_slice(),
                        [AgentLogKind::OperationDeliveryChanged {
                            operation: AgentOperationKind::Interrupt,
                            ..
                        }]
                    )
            })
    {
        store
            .check_cached_credit(session, &parent)
            .await
            .map_err(ApplyError::Driver)?
            .map_err(ApplyError::Domain)?;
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
