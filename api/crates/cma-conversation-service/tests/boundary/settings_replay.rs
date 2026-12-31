#[test]
fn settings_replay_boundaries() {
    use cma_conversation_service::settings_replay::rules::*;
    let exact = RuntimeBinding {
        agent: "a",
        conversation: "c",
        generation: 5,
    };
    assert!(replay_runtime(exact, exact));
    assert!(!replay_runtime(
        exact,
        RuntimeBinding {
            agent: "b",
            ..exact
        }
    ));
    assert!(!replay_runtime(
        exact,
        RuntimeBinding {
            conversation: "d",
            ..exact
        }
    ));
    assert!(!replay_runtime(
        exact,
        RuntimeBinding {
            generation: 6,
            ..exact
        }
    ));
    let lease = WorkerLease {
        holder: "manager",
        fence: 7,
        expires_at: b"2031-12-31T14:59:55Z",
    };
    assert!(replay_lease(
        "manager",
        7,
        b"2031-12-31T14:59:54Z",
        Some(lease)
    ));
    assert!(!replay_lease(
        "manager",
        7,
        b"2031-12-31T14:59:55Z",
        Some(lease)
    ));
    assert!(!replay_lease(
        "manager",
        7,
        b"2031-12-31T15:00:00Z",
        Some(lease)
    ));
    assert!(!replay_lease(
        "manager",
        8,
        b"2031-12-31T14:59:54Z",
        Some(lease)
    ));
    assert!(!replay_lease(
        "other",
        7,
        b"2031-12-31T14:59:54Z",
        Some(lease)
    ));
    assert!(!replay_lease("manager", 7, b"", None));
    assert!(replay_lease("manager", 7, b"2031-12", Some(lease)));
}

#[test]
fn settings_replay_preserves_fields_and_operation() {
    use cma_conversation_service::settings_replay::rules::*;

    let before = SettingFields { model: "model", effort: 1, permission: 2, prompt: None };
    assert!(replay_settings(Some(before), Some(before)));
    assert!(replay_settings(None, None));
    assert!(!replay_settings(Some(before), None));
    assert!(!replay_settings(Some(before), Some(SettingFields { model: "other", ..before })));
    assert!(!replay_settings(Some(before), Some(SettingFields { effort: 0, ..before })));
    assert!(!replay_settings(Some(before), Some(SettingFields { permission: 1, ..before })));
    assert!(!replay_settings(Some(before), Some(SettingFields { prompt: Some(""), ..before })));
    let retained = Some(ReplayOperation { sequence: 2, generation: 3 });
    assert!(replay_operation(true, AgentStatus::Ready, false, true, None, 2, 3, retained));
    assert!(!replay_operation(false, AgentStatus::Ready, false, true, None, 2, 3, retained));
    assert!(!replay_operation(true, AgentStatus::Working, false, true, None, 2, 3, retained));
    assert!(!replay_operation(true, AgentStatus::Ready, true, true, None, 2, 3, retained));
    assert!(!replay_operation(true, AgentStatus::Ready, false, false, None, 2, 3, retained));
    assert!(!replay_operation(true, AgentStatus::Ready, false, true, Some(8), 2, 3, retained));
    assert!(!replay_operation(true, AgentStatus::Ready, false, true, None, 4, 3, retained));
    assert!(!replay_operation(true, AgentStatus::Ready, false, true, None, 2, 4, retained));
}

#[test]
fn settings_prompt_changes_keep_absence_distinct_from_empty() {
    use cma_conversation_service::settings_replay::rules::changed_system_prompt;

    assert!(changed_system_prompt(None, Some("")));
    assert!(changed_system_prompt(Some(""), None));
    assert!(!changed_system_prompt(None, None));
    assert!(!changed_system_prompt(Some(""), Some("")));
    assert!(changed_system_prompt(Some("instructions"), Some("instructions ")));
}

#[test]
fn settings_prompt_support_requires_an_affirmative_runtime_reply() {
    use cma_conversation_service::settings_replay::rules::settings_prompt_support;

    assert!(!settings_prompt_support(None));
    assert!(!settings_prompt_support(Some(false)));
    assert!(settings_prompt_support(Some(true)));
}
