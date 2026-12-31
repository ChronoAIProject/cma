use cma_conversation_domain::lifecycle_states::{AgentState, SandboxState};
use cma_conversation_domain::task_progress::{
    agent_task_progress, gap_damages_turn, has_open_task_work, inside_recorded_log,
    logged_task_progress, task_in_sandbox, CompletedTurn, TaskLogEvent, TaskProgress,
};

#[test]
fn a_task_follows_its_sandbox() {
    use TaskProgress::{Completed, Failed, Paused, Starting, Stopped, Working};
    for (sandbox, expected) in [
        (SandboxState::Provisioning, Starting),
        (SandboxState::Active, Working),
        (SandboxState::Pausing, Paused),
        (SandboxState::Paused, Paused),
        (SandboxState::Reviving, Starting),
        (SandboxState::Rotating, Starting),
        (SandboxState::Retiring, Stopped),
        (SandboxState::Failed, Failed),
        (SandboxState::Retired, Stopped),
    ] {
        assert_eq!(task_in_sandbox(Working, sandbox), expected);
        assert_eq!(task_in_sandbox(Failed, sandbox), Failed);
        assert_eq!(task_in_sandbox(Stopped, sandbox), Stopped);
    }
    assert_eq!(task_in_sandbox(Completed, SandboxState::Active), Completed);
}

#[test]
fn every_other_agent_status_names_the_progress() {
    for (status, expected) in [
        (AgentState::Ready, None),
        (AgentState::Starting, Some(TaskProgress::Starting)),
        (AgentState::Restarting, Some(TaskProgress::Starting)),
        (AgentState::Working, Some(TaskProgress::Working)),
        (
            AgentState::WaitingApproval,
            Some(TaskProgress::WaitingApproval),
        ),
        (AgentState::Paused, Some(TaskProgress::Paused)),
        (AgentState::Stopping, Some(TaskProgress::Stopped)),
        (AgentState::Stopped, Some(TaskProgress::Stopped)),
        (AgentState::Deleting, Some(TaskProgress::Stopped)),
        (AgentState::Deleted, Some(TaskProgress::Stopped)),
        (AgentState::Failed, Some(TaskProgress::Failed)),
    ] {
        assert_eq!(agent_task_progress(status), expected);
    }
}

#[test]
fn open_work_keeps_a_ready_agent_working() {
    assert!(!has_open_task_work(false, None, false, false, false));
    assert!(has_open_task_work(true, None, false, false, false));
    assert!(has_open_task_work(false, Some(0), false, false, false));
    assert!(has_open_task_work(false, None, true, false, false));
    assert!(has_open_task_work(false, None, false, true, false));
    assert!(has_open_task_work(false, None, false, false, true));
}

#[test]
fn rows_count_up_to_the_recorded_head() {
    assert!(inside_recorded_log(true, 4, 4));
    assert!(!inside_recorded_log(true, 5, 4));
    assert!(!inside_recorded_log(false, 4, 4));
}

#[test]
fn a_gap_inside_the_turn_fails_the_task() {
    assert!(gap_damages_turn(true, 2, 3, 4));
    assert!(!gap_damages_turn(true, 3, 3, 4));
    assert!(!gap_damages_turn(true, 2, 4, 4));
    assert!(!gap_damages_turn(false, 2, 3, 4));
}

#[test]
fn the_latest_row_names_the_outcome() {
    use CompletedTurn::{Later, Setup, Task, Unnamed};
    for (event, expected) in [
        (TaskLogEvent::Created, TaskProgress::NotStarted),
        (TaskLogEvent::TurnStarted, TaskProgress::Working),
        (TaskLogEvent::TurnFailed, TaskProgress::Failed),
        (TaskLogEvent::TurnInterrupted, TaskProgress::Stopped),
        (TaskLogEvent::Other, TaskProgress::Unknown),
    ] {
        for purpose in [Setup, Task, Unnamed, Later] {
            assert_eq!(logged_task_progress(event, true, purpose), expected);
            assert_eq!(logged_task_progress(event, false, purpose), expected);
        }
    }
    for (purpose, expected) in [
        (Setup, TaskProgress::NotStarted),
        (Task, TaskProgress::Completed),
        (Unnamed, TaskProgress::Unknown),
        (Later, TaskProgress::Completed),
    ] {
        let event = TaskLogEvent::TurnCompleted;
        assert_eq!(logged_task_progress(event, false, purpose), expected);
        assert_eq!(
            logged_task_progress(event, true, purpose),
            TaskProgress::Failed
        );
    }
}
