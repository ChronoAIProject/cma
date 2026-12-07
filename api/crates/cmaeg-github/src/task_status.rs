#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskConsumerState {
    Received,
    Queued,
    Dispatching,
    Accepted,
    Produced,
    Completed,
    Refused,
    Failed,
    Unknown,
}

pub fn project_task_status(states: impl IntoIterator<Item = TaskConsumerState>) -> &'static str {
    let mut any = false;
    let mut all_completed = true;
    let mut has_refused = false;
    let mut has_failed = false;
    let mut has_unknown = false;
    let mut has_running = false;
    for state in states {
        any = true;
        if state != TaskConsumerState::Completed {
            all_completed = false;
        }
        match state {
            TaskConsumerState::Refused => has_refused = true,
            TaskConsumerState::Failed => has_failed = true,
            TaskConsumerState::Unknown => has_unknown = true,
            TaskConsumerState::Dispatching
            | TaskConsumerState::Accepted
            | TaskConsumerState::Produced => has_running = true,
            TaskConsumerState::Received
            | TaskConsumerState::Queued
            | TaskConsumerState::Completed => {}
        }
    }
    if has_refused {
        "owner_action"
    } else if has_failed {
        "failed"
    } else if has_unknown {
        "recovering"
    } else if any && all_completed {
        "succeeded"
    } else if has_running {
        "running"
    } else {
        "queued"
    }
}
