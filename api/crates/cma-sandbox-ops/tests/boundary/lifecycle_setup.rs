use cma_sandbox_ops::lifecycle_setup_rules::*;

#[test]
fn setup_kind_rule() {
    assert_eq!(
        setup_kind(true, true, true),
        (SetupKind::PublicRepository, true)
    );
    assert_eq!(
        setup_kind(false, true, false),
        (SetupKind::Repository, false)
    );
    assert_eq!(
        setup_kind(false, false, false),
        (SetupKind::EmptyWorkspace, false)
    );
}
#[test]
fn first_message_source_rule() {
    assert_eq!(
        first_message_source(true, true, true, true),
        FirstMessageSource::Initial
    );
    assert_eq!(
        first_message_source(false, true, true, true),
        FirstMessageSource::Captured
    );
    assert_eq!(
        first_message_source(false, false, true, true),
        FirstMessageSource::None
    );
    assert_eq!(
        first_message_source(false, false, false, true),
        FirstMessageSource::LegacyBuilder
    );
    assert_eq!(
        first_message_source(false, true, false, false),
        FirstMessageSource::None
    );
}

#[test]
fn setup_messages_preserve_stored_bytes() {
    use cma_sandbox_ops::lifecycle_setup::{first_message, setup_message_for};
    let repository = r#"{"url":"https://github.com/chronoproject/example","reference":"main"}"#;
    let public_setup = "Your CMA Workspace contains the selected public GitHub repository at the verified source commit. Preserve the prepared source and existing Git metadata. Briefly confirm local Workspace readiness and wait for the owner's next task.";
    let empty_setup = "You are running in a CMA workspace. Preserve existing files and changes. This is local workspace readiness only; no repository or external-service task has been requested. Do not probe GitHub or other optional services, or request access merely for readiness. Briefly report readiness and wait for the user's next task. For a later user task, request access only when that task requires it.";
    assert_eq!(
        setup_message_for(true, false, Some(repository)),
        public_setup
    );
    assert_eq!(setup_message_for(false, false, None), empty_setup);
    let ordinary = setup_message_for(false, false, Some(repository));
    let original = first_message(Some(repository));
    assert_eq!(ordinary, original);
    assert!(ordinary.contains(r#"The user selected this GitHub repository: {"url":"https://github.com/chronoproject/example","reference":"main"}."#));
    let desktop = setup_message_for(true, true, None);
    assert!(desktop.starts_with(&format!(
        "{public_setup} This Sandbox also includes a shared Linux desktop on DISPLAY=:99"
    )));
    assert!(desktop.ends_with("wait for a user task before interacting with the desktop."));
}

#[test]
fn admitted_setup_preserves_source_bytes_and_lazy_fallback() {
    use cma_sandbox_ops::lifecycle_setup::admitted::admitted_first_message;
    use std::cell::Cell;

    let calls = Cell::new(0);
    let repository_json = || {
        calls.set(calls.get() + 1);
        Some(r#"{"url":"https://github.com/chronoproject/example","reference":"main"}"#.to_owned())
    };
    let task = "Owner's first task\n";
    let saved = "Captured setup\nKeep every byte.\n";

    for behavior in [
        SetupBehavior::Legacy,
        SetupBehavior::PromptRepository,
        SetupBehavior::ManagedRepository,
        SetupBehavior::RepositoryChoice,
        SetupBehavior::PublicRepository,
    ] {
        assert_eq!(
            admitted_first_message(Some(task), Some(saved), behavior, repository_json).as_deref(),
            Some(task),
        );
    }
    assert_eq!(
        admitted_first_message(
            None,
            Some(saved),
            SetupBehavior::RepositoryChoice,
            repository_json
        )
        .as_deref(),
        Some(saved),
    );
    assert_eq!(
        admitted_first_message(None, None, SetupBehavior::PublicRepository, repository_json),
        None,
    );
    assert_eq!(
        admitted_first_message(None, Some(saved), SetupBehavior::Legacy, repository_json),
        None,
    );
    assert_eq!(calls.get(), 0);

    let rebuilt = admitted_first_message(
        None,
        None,
        SetupBehavior::ManagedRepository,
        repository_json,
    )
    .unwrap();
    assert!(rebuilt.contains("The user selected this GitHub repository: {\"url\":\"https://github.com/chronoproject/example\",\"reference\":\"main\"}."));
    assert_eq!(calls.get(), 1);
    assert!(matches!(
        admitted_first_message_purpose(Some(task)),
        MessagePurpose::Task
    ));
    assert!(matches!(
        admitted_first_message_purpose(None),
        MessagePurpose::Setup
    ));
}
