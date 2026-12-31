use cma_sandbox_domain::agent_observation_records::{AgentObservations, AgentUsageCheckpoint};
use cma_sandbox_domain::agent_read_records::AgentListQuery;
use cma_sandbox_domain::agent_runtime_metadata::AgentDescriptionSource;
use cma_sandbox_domain::status::AgentStatus;
use cma_types::{SandboxId, WorkspaceId};
use serde_json::json;

#[test]
fn inventory_checks_each_original_filter() {
    let sandbox = SandboxId("sandbox".into());
    let workspace = WorkspaceId("workspace".into());
    let status = AgentStatus::Ready;
    let filter = AgentListQuery {
        sandbox_id: Some(sandbox.clone()),
        workspace_id: Some(workspace.clone()),
        status: Some(status),
    };
    assert!(filter.matches(&sandbox, &workspace, status));
    assert!(!filter.matches(&SandboxId("other".into()), &workspace, status));
    assert!(!filter.matches(&sandbox, &WorkspaceId("other".into()), status));
    assert!(!filter.matches(&sandbox, &workspace, AgentStatus::Failed));
    assert!(AgentListQuery::default().matches(&sandbox, &workspace, AgentStatus::Failed));
}

#[test]
fn observation_empty_requires_all_six_fields_absent() {
    let empty = AgentObservations::default();
    assert!(empty.is_empty());

    let edits: [fn(&mut AgentObservations); 5] = [
        |row| row.metadata.working_directory = Some(String::new()),
        |row| row.metadata.description = Some(String::new()),
        |row| row.metadata.description_source = Some(AgentDescriptionSource::ProviderTitle),
        |row| row.metadata.description_is_setup_preview = true,
        |row| row.usage = Some(AgentUsageCheckpoint::default()),
    ];
    for edit in edits {
        let mut row = empty.clone();
        edit(&mut row);
        assert!(!row.is_empty());
    }

    let mut task = empty;
    task.task_acceptance = Some(serde_json::from_value(json!({
        "version": 1,
        "task_id": "cmd_test",
        "turn_sequence": 1,
        "verdict": {"status": "in_progress"},
        "requirements": [],
        "completed_steps": [],
        "deliveries": {},
        "history_incomplete": false,
    })).unwrap());
    assert!(!task.is_empty());
}
