use super::*;
use layer2_core::sandbox::store::AgentLogStore;
use layer2_core::sandbox::work_retry::WorkRetryFailure;
use layer2_core::sandbox::{
    AgentLogEntry, AgentLogKind, AgentWorkStep, SandboxStatus, SandboxWorkStep,
};
use mongodb::bson::Bson;

pub(super) async fn resume_close_retry(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    admitted: Option<&RetirementAction>,
    child: Option<&Agent>,
    at: &str,
) -> Result<(), SandboxStoreError> {
    WorkAuthority::current()?;
    if parent.status != SandboxStatus::Retiring
        || parent.work.step != SandboxWorkStep::StopAgents
        || admitted.is_some_and(|action| {
            action.phase != RetirementPhase::Admitted || !action.matches(parent)
        })
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut retry = None;
    if let Some(child) = child.filter(|child| {
        close_retry_is_due_later(parent, child, at)
            && admitted.is_none_or(|action| {
                child.id.as_str() == action.observation.receiver.owner.agent_id
            })
    }) {
        match store
            .agent_log_entry(&child.id, child.conversation.last_seq)
            .await
        {
            Ok(Some(last)) if is_receiver_close_failure(child, &last) => retry = Some((child, at)),
            Ok(_) => (),
            Err(error) => {
                tracing::debug!(agent_id = %child.id, %error, "Close retry evidence is unavailable");
            }
        }
    }
    if admitted.is_none() && retry.is_none() {
        return Ok(());
    }
    transact(store, parent, admitted, None, None, retry).await
}

pub(crate) fn close_retry_is_due_later(parent: &Sandbox, child: &Agent, at: &str) -> bool {
    child.sandbox_id == parent.id
        && child.owner == parent.owner
        && child.status.is_live()
        && child.requested_stop_reason.is_some()
        && child.work.step == AgentWorkStep::CloseProcess
        && child.work.lease.is_none()
        && child.work.cleanup_not_before.is_none()
        && child.work.attempts > 0
        && child.work.attempts < WorkRetryFailure::Transient.retry_budget()
        && child.work.ready_at.as_str() > at
        && parent
            .runtime
            .as_ref()
            .and_then(|binding| binding.provision_generation)
            .is_some_and(|generation| {
                generation > 0 && child.conversation.runtime_generation == Some(generation)
            })
}

pub(crate) fn is_receiver_close_failure(child: &Agent, last: &AgentLogEntry) -> bool {
    last.agent_id == child.id
        && last.seq == child.conversation.last_seq
        && matches!(&last.kind, AgentLogKind::WorkStepFailed {
            step: AgentWorkStep::CloseProcess,
            failure,
        } if receiver_unavailable(failure))
}

fn receiver_unavailable(failure: &layer2_core::sandbox::TypedFailure) -> bool {
    let unavailable = match failure.class.as_str() {
        "agent_runtime_unavailable" => Some(failure.detail.as_str()),
        // Older CloseProcess retries retained AdapterError's Display text.
        "agent_cleanup_unavailable" => failure.detail.strip_prefix("runtime unavailable: "),
        _ => None,
    };
    unavailable.is_some_and(|detail| !crate::sandbox::work_retry::replaced_runtime(detail))
}

async fn advance_close_due_time(
    store: &MongoSandboxStore,
    child: &Agent,
    at: &str,
    session: &mut ClientSession,
) -> Result<bool, LifecycleLoadError> {
    use LifecycleLoadError::{Domain, Driver};
    let number = |value| {
        signed(value, "Close retry revision or sequence")
            .map_err(|_| Domain(SandboxStoreError::Conflict))
    };
    let revision = number(child.revision)?;
    let next = child
        .revision
        .checked_add(1)
        .ok_or(Domain(SandboxStoreError::Conflict))?;
    let last_seq = number(child.conversation.last_seq)?;
    let filter = crate::store::work_schema::query(
        crate::store::work_claim_authority::without_ledger_maintenance(doc! {
            "_id": child.id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": revision,
            "record.revision": revision,
            "sandbox_id": child.sandbox_id.as_str(),
            "record.sandbox_id": child.sandbox_id.as_str(),
            "owner": child.owner.as_str(),
            "record.owner": child.owner.as_str(),
            "last_seq": last_seq,
            "work_pending": true,
            "work_ready_at": &child.work.ready_at,
            "record.work.ready_at": &child.work.ready_at,
            "record.work.step": "close_process",
            "record.work.attempts": i64::from(child.work.attempts),
            "record.work.cleanup_not_before": Bson::Null,
            "record.work.lease": Bson::Null,
            "work_lease_holder": Bson::Null,
            "work_lease_fence": Bson::Null,
            "work_lease_expires_at": Bson::Null,
            "channel_reuse_cleanup_execution": { "$exists": false },
            "channel_history_seal": { "$exists": false },
            "$expr": { "$gt": [
                {"$convert": {
                    "input": "$work_ready_at",
                    "to": "date",
                    "onError": Bson::Null,
                    "onNull": Bson::Null,
                }},
                "$$NOW",
            ] },
        }),
    );
    let Some(row) = store
        .agents
        .find_one(filter.clone())
        .session(&mut *session)
        .await
        .map_err(Driver)?
    else {
        return Ok(false);
    };
    let current = crate::store::agents::read_agent(&row).map_err(Domain)?;
    if current != *child {
        return Ok(false);
    }
    let mut next_child = current.clone();
    next_child.revision = next;
    next_child.work.ready_at = at.to_owned();
    let revision = number(next_child.revision)?;
    let mut fields = doc! {
        "revision": revision,
        "record.revision": revision,
        "work_ready_at": at,
        "record.work.ready_at": at,
    };
    crate::store::agent_log_integrity::carry_integrity_for_revision(
        &row,
        &current,
        &next_child,
        &mut fields,
    )
    .map_err(Domain)?;
    let result = store
        .agents
        .update_one(filter, doc! { "$set": fields })
        .session(session)
        .await
        .map_err(Driver)?;
    Ok(result.matched_count == 1)
}

pub(super) async fn transact(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    previous: Option<&RetirementAction>,
    next: Option<&RetirementAction>,
    captured: Option<&capture::CapturedRetirementObservation>,
    retry: Option<(&Agent, &str)>,
) -> Result<(), SandboxStoreError> {
    WorkAuthority::current()?;
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let result =
            transaction(store, parent, previous, next, captured, retry, &mut session).await;
        match result {
            Ok(()) => {}
            Err(LifecycleLoadError::Driver(error)) if retryable_body_error(&error) => {
                let _ = session.abort_guarded().await;
                continue;
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(match error {
                    LifecycleLoadError::Driver(error) => unavailable(error),
                    LifecycleLoadError::Domain(error) => error,
                });
            }
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(()),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(error) if retry.is_some() => return Err(unavailable(error)),
            CommitOutcome::Unknown(error) => {
                return reconciliation::prove_commit(
                    store,
                    &parent.id,
                    next,
                    session.operation_time(),
                    error,
                )
                .await;
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(SandboxStoreError::Conflict)
}

async fn transaction(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    previous: Option<&RetirementAction>,
    next: Option<&RetirementAction>,
    captured: Option<&capture::CapturedRetirementObservation>,
    retry: Option<(&Agent, &str)>,
    session: &mut ClientSession,
) -> Result<(), LifecycleLoadError> {
    use LifecycleLoadError::{Domain, Driver};
    start_transaction(session).await.map_err(Driver)?;
    let mut filter = crate::store::work_schema::query(doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": signed(parent.revision, "retirement parent revision")
            .map_err(|_| Domain(SandboxStoreError::Conflict))?,
        "$and": [crate::store::work_claim_authority::sandbox_claim(parent).map_err(Domain)?],
    });
    if retry.is_some() {
        filter = crate::store::sandbox_quarantine::exclude(filter);
    }
    let row = store
        .sandboxes
        .find_one(filter.clone())
        .session(&mut *session)
        .await
        .map_err(Driver)?
        .ok_or(Domain(SandboxStoreError::Conflict))?;
    let current = read_sandbox(&row).map_err(Domain)?;
    if current.id != parent.id
        || current.runtime != parent.runtime
        || current.owner != parent.owner
        || current.status != parent.status
        || current.lifecycle != parent.lifecycle
        || action_from(&row).map_err(Domain)?.as_ref() != previous
    {
        return Err(Domain(SandboxStoreError::Conflict));
    }
    if let Some(action) = next {
        let first = previous.is_none();
        let agents = load_sandbox_agents(store, &parent.id, session).await?;
        if !action.matches(parent)
            || (first
                && captured.is_none()
                && observation_from(&row).map_err(Domain)?.as_ref() != Some(&action.observation))
            || (first && writer_fences(&row).map_err(Domain)? != action.writer_fences)
            || (first && participants(parent, &agents).map_err(Domain)? != action.children)
            || (!first && !action.covers(parent, &agents).map_err(Domain)?)
        {
            return Err(Domain(SandboxStoreError::Conflict));
        }
        if let Some(captured) = captured {
            captured
                .fence_admission(store, &row, &current, &agents, action, session)
                .await?;
        }
    }
    filter.insert(
        FIELD,
        previous
            .map_or_else(
                || Ok(mongodb::bson::Bson::Document(doc! {"$exists":false})),
                encoded,
            )
            .map_err(Domain)?,
    );
    let woke = if let Some((child, at)) = retry {
        advance_close_due_time(store, child, at, session).await?
    } else {
        false
    };
    if retry.is_some() && !woke && previous.is_none() {
        return Ok(());
    }
    let mut change = match next {
        Some(action) => doc! {"$set": {FIELD: encoded(action).map_err(Domain)?}},
        None => doc! {"$unset": {FIELD: ""}},
    };
    if woke {
        // Serialize the child wake against any concurrent parent or custody write.
        change.insert("$inc", doc! {CHILD_WRITE_FENCE: 1_i64});
    }
    let updated = store
        .sandboxes
        .update_one(filter, change)
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    if updated.matched_count == 1 {
        Ok(())
    } else {
        Err(Domain(SandboxStoreError::Conflict))
    }
}
