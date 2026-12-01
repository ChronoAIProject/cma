//! Bring outstanding child stop work forward atomically with operator resume.
use super::{classify_write, read_agent, signed, ApplyError, MongoSandboxStore, SandboxStoreError};
use layer2_core::sandbox::store::{
    missing_runtime_restart_teardown_is_eligible, missing_runtime_stop_is_eligible,
    MAX_SANDBOX_LIFECYCLE_AGENTS,
};
use layer2_core::sandbox::{
    AgentWorkStep, Sandbox, SandboxEventKind, SandboxStatus, SandboxWorkStep,
};
use mongodb::bson::{doc, Bson};
use mongodb::ClientSession;

pub(super) async fn after_resume(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    current: &Sandbox,
    next: &Sandbox,
    at: &str,
    event: &SandboxEventKind,
) -> Result<(), ApplyError> {
    if !store.missing_runtime_stop_enabled
        || next.runtime.is_some()
        || next.lifecycle.suspended_runtime.is_some()
        || next.work.step != SandboxWorkStep::StopAgents
        || next.work.attempts != 0
        || next.work.ready_at != at
        || !current.retirement_retry_exhausted()
        || !matches!(
            event,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Retiring,
                to: SandboxStatus::Retiring,
            }
        )
    {
        return Ok(());
    }
    let filter = doc! {
        "sandbox_id": next.id.as_str(),
        "owner": next.owner.as_str(),
        "work_pending": true,
        "$and": [
            {
                "$or": [
                    {
                        "status": { "$in": ["ready", "working", "waiting_approval"] },
                        "record.work.step": "close_process",
                    },
                    {
                        "status": "starting",
                        "record.work.step": "restart_teardown",
                    },
                ],
            },
            {
                "$or": [
                    { "work_ready_at": { "$gt": at } },
                    { "work_lease_expires_at": { "$type": "string" } },
                ],
            },
        ],
        "channel_reuse_cleanup_execution": { "$exists": false },
        "channel_history_seal": { "$exists": false },
    };
    let mut rows = store
        .agents
        .find(filter.clone())
        .limit((MAX_SANDBOX_LIFECYCLE_AGENTS + 1) as i64)
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let mut count = 0;
    while let Some(row) = rows.next(&mut *session).await {
        let row = row.map_err(ApplyError::Driver)?;
        count += 1;
        if count > MAX_SANDBOX_LIFECYCLE_AGENTS {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let agent = read_agent(&row).map_err(ApplyError::Domain)?;
        let eligible = match agent.work.step {
            AgentWorkStep::CloseProcess => missing_runtime_stop_is_eligible(&agent, next),
            AgentWorkStep::RestartTeardown => {
                let (teardown, _) =
                    crate::store::agent_control_transaction::restart_teardown::read(&row, &agent)
                        .map_err(ApplyError::Domain)?;
                teardown.acceptance.source.as_ref().is_some_and(|source| {
                    missing_runtime_restart_teardown_is_eligible(&agent, next, &source.stop.runtime)
                })
            }
            _ => false,
        };
        if !eligible {
            continue;
        }
        let mut exact = filter.clone();
        exact.insert("_id", agent.id.as_str());
        exact.insert("revision", revision(agent.revision)?);
        let wake_revision = agent
            .revision
            .checked_add(1)
            .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
        // The original binding is gone. Fence the previous CloseProcess or
        // RestartTeardown claim so its proof or retry cannot publish across
        // this resume. The next claim still receives a strictly higher fence.
        let update = doc! { "$set": {
            "revision": revision(wake_revision)?,
            "record.revision": revision(wake_revision)?,
            "work_ready_at": at,
            "record.work.ready_at": at,
            "work_lease_holder": Bson::Null,
            "work_lease_fence": Bson::Null,
            "work_lease_expires_at": Bson::Null,
        }, "$unset": { "record.work.lease": "" }};
        let result = store
            .agents
            .update_one(exact, update)
            .session(&mut *session)
            .await
            .map_err(classify_write)?;
        if result.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(())
}

fn revision(value: u64) -> Result<i64, ApplyError> {
    signed(value, "Agent wake revision")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))
}
