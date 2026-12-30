use cma_kit_mongo::signed;
use futures_util::TryStreamExt;
use layer2_core::ids::LaunchId;
use layer2_core::trigger_domain::{Launch, LaunchEvent, LaunchStoreError, MAX_LAUNCH_EVENT_LIMIT};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use mongodb::{ClientSession, Collection};

use crate::launch_store_documents::read_event;
use crate::launch_store_event_log_rules::{
    check_event_row, event_history_count_matches, event_history_head_count, event_page_count,
    event_page_limit_valid, event_readback_index, event_readback_matches, EventRowError,
};
use crate::launch_store_event_readback::event_readback;
use crate::launch_store_validation_rules::next_launch_event;

pub enum ReadError {
    Domain(LaunchStoreError),
    Driver(mongodb::error::Error),
}

// formal: blocked — mongodb::Collection and ClientSession read the page. event_page_count and check_event_row validate its cursor and rows. | validate_limit
pub async fn events(
    events: &Collection<Document>,
    id: &LaunchId,
    head: u64,
    after: u64,
    limit: u16,
    session: &mut ClientSession,
) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
    validate_limit(limit)?;
    let count = event_page_count(head, after, limit).ok_or(LaunchStoreError::InvalidCursor)?;
    let mut cursor = events
        .find(doc! {
            "launch_id": id.as_str(),
            "seq": { "$gt": storage_integer(after, "Launch event cursor")? },
        })
        .read_concern(ReadConcern::snapshot())
        .sort(doc! { "seq": 1_i32 })
        .limit(i64::from(limit))
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let mut rows = Vec::with_capacity(count as usize);
    while let Some(document) = cursor
        .stream(&mut *session)
        .try_next()
        .await
        .map_err(unavailable)?
    {
        rows.push(read_event(&document)?);
    }
    let first =
        next_launch_event(after).ok_or_else(|| corrupt("Launch event sequence overflow"))?;
    validate_slice(&rows, id, first, count as usize)?;
    Ok(rows)
}

// formal: blocked — mongodb::Collection reads the snapshot. validate_complete checks its decoded history. | validate_complete
pub async fn verify_snapshot(
    events: &Collection<Document>,
    launch: &Launch,
    session: &mut ClientSession,
) -> Result<(), LaunchStoreError> {
    let mut cursor = events
        .find(doc! { "launch_id": launch.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .sort(doc! { "seq": 1_i32 })
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let documents = cursor
        .stream(&mut *session)
        .try_collect::<Vec<Document>>()
        .await
        .map_err(unavailable)?;
    let rows = decode(&documents)?;
    validate_complete(&rows, launch)
}

// formal: blocked — mongodb::Collection reads within the caller's ClientSession. validate_complete checks its decoded history. | validate_complete
pub async fn verify_in_session(
    events: &Collection<Document>,
    launch: &Launch,
    session: &mut ClientSession,
) -> Result<(), ReadError> {
    let mut cursor = events
        .find(doc! { "launch_id": launch.id.as_str() })
        .sort(doc! { "seq": 1_i32 })
        .session(&mut *session)
        .await
        .map_err(ReadError::Driver)?;
    let documents = cursor
        .stream(&mut *session)
        .try_collect::<Vec<Document>>()
        .await
        .map_err(ReadError::Driver)?;
    let rows = decode(&documents).map_err(ReadError::Domain)?;
    validate_complete(&rows, launch).map_err(ReadError::Domain)
}

// formal: no decision — Return whether MongoDB supplied a matching row.
pub async fn exists_in_session(
    events: &Collection<Document>,
    id: &LaunchId,
    session: &mut ClientSession,
) -> Result<bool, ReadError> {
    events
        .find_one(doc! { "launch_id": id.as_str() })
        .projection(doc! { "_id": 1_i32 })
        .session(session)
        .await
        .map(|row| row.is_some())
        .map_err(ReadError::Driver)
}

// formal: blocked — mongodb::Collection reads the receipt snapshot. event_readback_index selects a retained row and event_readback_matches checks its full content. | event_readback_matches
pub async fn snapshot_matches(
    events: &Collection<Document>,
    launch: &Launch,
    expected: &[LaunchEvent],
    session: &mut ClientSession,
) -> Result<bool, LaunchStoreError> {
    let mut cursor = events
        .find(doc! { "launch_id": launch.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .sort(doc! { "seq": 1_i32 })
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let documents = cursor
        .stream(&mut *session)
        .try_collect::<Vec<Document>>()
        .await
        .map_err(unavailable)?;
    let rows = decode(&documents)?;
    if validate_complete(&rows, launch).is_err() {
        return Ok(false);
    }
    for expected in expected {
        let Some(index) = event_readback_index(expected.seq, rows.len()) else {
            return Ok(false);
        };
        let actual = &rows[index];
        if !event_readback_matches(event_readback(actual), event_readback(expected)) {
            return Err(corrupt("Launch event sequence contains conflicting data"));
        }
    }
    Ok(true)
}

fn decode(documents: &[Document]) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
    documents.iter().map(read_event).collect()
}

// formal: core — Project the Launch event head and check exact length before checking rows. | event_history_head_count
fn validate_complete(rows: &[LaunchEvent], launch: &Launch) -> Result<(), LaunchStoreError> {
    let count = event_history_head_count(launch.event_head)
        .ok_or_else(|| corrupt("Launch event head exceeds this server's address space"))?;
    validate_slice(rows, &launch.id, 1, count)
}

// formal: core — Check exact length and validate every row against its index and Launch. | check_event_row
fn validate_slice(
    rows: &[LaunchEvent],
    id: &LaunchId,
    first: u64,
    expected_count: usize,
) -> Result<(), LaunchStoreError> {
    if !event_history_count_matches(rows.len(), expected_count) {
        return Err(corrupt("Launch event history has a gap or orphan row"));
    }
    for (offset, event) in rows.iter().enumerate() {
        check_event_row(
            first,
            offset as u64,
            id.as_str(),
            event.launch_id.as_str(),
            event.seq,
        )
        .map_err(|error| match error {
            EventRowError::SequenceOverflow => corrupt("Launch event sequence overflow"),
            EventRowError::Noncontiguous => corrupt("Launch event history is not contiguous"),
        })?;
    }
    Ok(())
}

// formal: core — Convert the proved page limit result to the public cursor refusal. | event_page_limit_valid
pub fn validate_limit(limit: u16) -> Result<(), LaunchStoreError> {
    if event_page_limit_valid(limit, MAX_LAUNCH_EVENT_LIMIT) {
        Ok(())
    } else {
        Err(LaunchStoreError::InvalidCursor)
    }
}

fn storage_integer(value: u64, field: &str) -> Result<i64, LaunchStoreError> {
    signed(value, field).map_err(corrupt)
}

fn corrupt(detail: impl Into<String>) -> LaunchStoreError {
    LaunchStoreError::Corrupt(detail.into())
}

fn unavailable(error: impl std::fmt::Display) -> LaunchStoreError {
    LaunchStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::trigger_domain::LaunchEventKind;

    fn event(seq: u64) -> LaunchEvent {
        LaunchEvent {
            launch_id: LaunchId("lch_one".into()),
            seq,
            appended_at: "2026-09-05T00:00:00Z".into(),
            kind: LaunchEventKind::Created,
        }
    }

    #[test]
    fn slices_reject_gaps_or_rows_above_the_head() {
        assert!(validate_slice(&[event(1), event(2)], &LaunchId("lch_one".into()), 1, 2).is_ok());
        assert!(validate_slice(&[event(1), event(3)], &LaunchId("lch_one".into()), 1, 2).is_err());
        assert!(validate_slice(&[event(1), event(2)], &LaunchId("lch_one".into()), 1, 1).is_err());
    }

    #[test]
    fn readback_projection_matches_retained_event_equality() {
        use layer2_core::sandbox::FirstMessageDelivery;
        use layer2_core::trigger_domain::{
            LaunchBlockedReason, LaunchEffectKind, LaunchFailure, LaunchState, LaunchStep,
            LaunchStepKey, LaunchStepStatus, RepeatChoice, ServiceRequirementState,
        };
        use layer2_core::{AgentId, SandboxId, ServiceId, WorkspaceId};

        let when = "2026-09-05T00:00:00Z";
        let missing = LaunchBlockedReason::ConnectionRequired {
            service: ServiceId::new("github"),
        };
        let mut kinds = vec![
            LaunchEventKind::Created,
            LaunchEventKind::ConfirmationRecorded,
            LaunchEventKind::Cancelled,
            LaunchEventKind::Completed,
            LaunchEventKind::Blocked {
                reason: missing.clone(),
            },
            LaunchEventKind::Resumed { reason: missing },
            LaunchEventKind::Blocked {
                reason: LaunchBlockedReason::ConnectionRequired {
                    service: ServiceId::new("jira"),
                },
            },
            LaunchEventKind::Blocked {
                reason: LaunchBlockedReason::RecoveryRequired,
            },
            LaunchEventKind::StateChanged {
                from: LaunchState::Resolving,
                to: LaunchState::SandboxPending,
            },
            LaunchEventKind::StateChanged {
                from: LaunchState::Resolving,
                to: LaunchState::Ready,
            },
            LaunchEventKind::RetryScheduled {
                attempt: 1,
                retry_at: when.into(),
            },
            LaunchEventKind::RetryScheduled {
                attempt: 2,
                retry_at: when.into(),
            },
            LaunchEventKind::Deferred {
                retry_at: when.into(),
            },
            LaunchEventKind::Deferred {
                retry_at: "2026-09-05T00:01:00Z".into(),
            },
            LaunchEventKind::SandboxResolved {
                sandbox_id: SandboxId("sbx_one".into()),
                reused: false,
            },
            LaunchEventKind::SandboxResolved {
                sandbox_id: SandboxId("sbx_one".into()),
                reused: true,
            },
            LaunchEventKind::SandboxResolved {
                sandbox_id: SandboxId("sbx_two".into()),
                reused: true,
            },
            LaunchEventKind::SandboxReplaced {
                previous_sandbox_id: SandboxId("sbx_one".into()),
                sandbox_id: SandboxId("sbx_two".into()),
            },
            LaunchEventKind::SandboxReplaced {
                previous_sandbox_id: SandboxId("sbx_other".into()),
                sandbox_id: SandboxId("sbx_two".into()),
            },
            LaunchEventKind::SandboxReplaced {
                previous_sandbox_id: SandboxId("sbx_other".into()),
                sandbox_id: SandboxId("sbx_one".into()),
            },
            LaunchEventKind::WorkspaceResolved {
                workspace_id: WorkspaceId("wks_one".into()),
                reused: false,
            },
            LaunchEventKind::WorkspaceResolved {
                workspace_id: WorkspaceId("wks_one".into()),
                reused: true,
            },
            LaunchEventKind::WorkspaceResolved {
                workspace_id: WorkspaceId("wks_two".into()),
                reused: true,
            },
            LaunchEventKind::WorkspaceReplaced {
                previous_workspace_id: WorkspaceId("wks_one".into()),
                workspace_id: WorkspaceId("wks_two".into()),
            },
            LaunchEventKind::WorkspaceReplaced {
                previous_workspace_id: WorkspaceId("wks_other".into()),
                workspace_id: WorkspaceId("wks_two".into()),
            },
            LaunchEventKind::WorkspaceReplaced {
                previous_workspace_id: WorkspaceId("wks_other".into()),
                workspace_id: WorkspaceId("wks_one".into()),
            },
            LaunchEventKind::AgentResolved {
                agent_id: AgentId("agt_one".into()),
                reused: false,
            },
            LaunchEventKind::AgentResolved {
                agent_id: AgentId("agt_one".into()),
                reused: true,
            },
            LaunchEventKind::AgentResolved {
                agent_id: AgentId("agt_two".into()),
                reused: true,
            },
            LaunchEventKind::RepeatChoiceRecorded {
                choice: RepeatChoice::Resume,
            },
            LaunchEventKind::RepeatChoiceRecorded {
                choice: RepeatChoice::New,
            },
            LaunchEventKind::RequirementChanged {
                service: ServiceId::new("github"),
                state: ServiceRequirementState::Inactive,
            },
            LaunchEventKind::RequirementChanged {
                service: ServiceId::new("github"),
                state: ServiceRequirementState::Satisfied,
            },
            LaunchEventKind::RequirementChanged {
                service: ServiceId::new("jira"),
                state: ServiceRequirementState::Satisfied,
            },
            LaunchEventKind::EffectReconciled {
                kind: LaunchEffectKind::CreateSandbox,
                result_id: "example".into(),
            },
            LaunchEventKind::EffectReconciled {
                kind: LaunchEffectKind::CreateWorkspace,
                result_id: "example".into(),
            },
            LaunchEventKind::EffectReconciled {
                kind: LaunchEffectKind::CreateWorkspace,
                result_id: "other".into(),
            },
            LaunchEventKind::FirstMessageChanged {
                state: FirstMessageDelivery::Queued,
            },
            LaunchEventKind::FirstMessageChanged {
                state: FirstMessageDelivery::Completed,
            },
        ];
        for (status, started_at, completed_at) in [
            (LaunchStepStatus::Pending, None, None),
            (LaunchStepStatus::Running, Some(when.into()), None),
            (
                LaunchStepStatus::Completed,
                Some(when.into()),
                Some(when.into()),
            ),
        ] {
            kinds.push(LaunchEventKind::StepChanged {
                step: LaunchStep {
                    key: LaunchStepKey::CheckingRequirements,
                    status,
                    safe_detail: "checking".into(),
                    started_at,
                    completed_at,
                },
            });
        }
        for retryable in [false, true] {
            kinds.push(LaunchEventKind::Failed {
                failure: LaunchFailure {
                    code: "example".into(),
                    safe_detail: "failed".into(),
                    retryable,
                    occurred_at: when.into(),
                },
            });
        }

        let rows = kinds
            .into_iter()
            .map(|kind| LaunchEvent { kind, ..event(7) })
            .collect::<Vec<_>>();
        for actual in &rows {
            assert!(event_readback_matches(
                event_readback(actual),
                event_readback(actual)
            ));
            for expected in &rows {
                assert_eq!(
                    event_readback_matches(event_readback(actual), event_readback(expected)),
                    actual == expected,
                    "{actual:?} vs {expected:?}",
                );
            }
        }
    }
}
