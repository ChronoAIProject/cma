use cma_sandbox_ops::lifecycle_validation_rules::*;

#[test]
fn lifecycle_name_rule() {
    assert!(lifecycle_name(true, 80, 64, false));
    assert!(!lifecycle_name(true, 80, 65, false));
    assert!(!lifecycle_name(true, 81, 64, false));
    assert!(!lifecycle_name(false, 4, 4, false));
    assert!(!lifecycle_name(true, 4, 4, true));
}
#[test]
fn lifecycle_message_rule() {
    assert!(lifecycle_message(true, 262_144, 262_144));
    assert!(!lifecycle_message(true, 262_145, 262_144));
    assert!(!lifecycle_message(false, 10, 262_144));
}
#[test]
fn lifecycle_context_rule() {
    assert_eq!(
        lifecycle_context(false, true, true, false),
        ContextDecision::Allowed
    );
    assert_eq!(
        lifecycle_context(true, true, true, true),
        ContextDecision::RepositoryNeedsNew
    );
    assert_eq!(
        lifecycle_context(true, false, true, true),
        ContextDecision::ChooseOne
    );
}
#[test]
fn lifecycle_identifier_rule() {
    assert!(lifecycle_identifier(b"a", 1));
    assert!(lifecycle_identifier(b"A_c-9", 5));
    assert!(!lifecycle_identifier(b"/", 1));
    assert!(!lifecycle_identifier(b"ab", 1));
    assert!(!lifecycle_identifier(b"", 5));
}
#[test]
fn lifecycle_repository_url_rule() {
    let clean = RepositoryUrlFacts {
        https: true,
        github: true,
        no_username: true,
        no_password: true,
        no_port: true,
        no_query: true,
        no_fragment: true,
        segments: 2,
        strict_task: true,
        valid_task_segments: true,
    };
    assert!(lifecycle_repository_url(clean));
    assert!(!lifecycle_repository_url(RepositoryUrlFacts {
        no_password: false,
        ..clean
    }));
    assert!(!lifecycle_repository_url(RepositoryUrlFacts {
        valid_task_segments: false,
        ..clean
    }));
    assert!(lifecycle_repository_url(RepositoryUrlFacts {
        strict_task: false,
        valid_task_segments: false,
        ..clean
    }));
}
#[test]
fn lifecycle_repository_ref_rule() {
    assert!(lifecycle_repository_ref(255, false, false, false));
    assert!(!lifecycle_repository_ref(128, false, true, false));
    assert!(!lifecycle_repository_ref(256, false, false, true));
}
#[test]
fn lifecycle_service_limit_rule() {
    assert!(lifecycle_service_limit(64));
    assert!(!lifecycle_service_limit(65));
}
#[test]
fn lifecycle_service_append_rule() {
    assert!(lifecycle_service_append(true, true));
    assert!(lifecycle_service_append(false, false));
    assert!(!lifecycle_service_append(false, true));
}
#[test]
fn recorded_lifecycle_agent_rule() {
    assert!(recorded_lifecycle_agent("s", "w", Some("op"), "s", "w", "op"));
    assert!(!recorded_lifecycle_agent("s", "w", Some("old"), "s", "w", "op"));
    assert!(!recorded_lifecycle_agent("s", "other", Some("op"), "s", "w", "op"));
    assert!(!recorded_lifecycle_agent("other", "w", Some("op"), "s", "w", "op"));
    assert!(!recorded_lifecycle_agent("s", "w", None, "s", "w", "op"));
}

#[test]
fn initial_title_retains_the_exact_name_except_in_automatic_mode() {
    use cma_sandbox_ops::lifecycle_validation_rules::{
        lifecycle_initial_title, LifecycleTitleMode,
    };

    let name = "Agent À";
    assert_eq!(lifecycle_initial_title(None, name), Some(name));
    assert_eq!(
        lifecycle_initial_title(Some(LifecycleTitleMode::Named), name),
        Some(name)
    );
    assert_eq!(
        lifecycle_initial_title(Some(LifecycleTitleMode::Automatic), name),
        None
    );
}

#[test]
fn retained_context_rejects_an_explicit_image_or_a_malformed_id() {
    use cma_sandbox_ops::lifecycle_validation_rules::lifecycle_retained_context;

    let max = [b'a'; 256];
    let oversized = [b'a'; 257];
    assert!(lifecycle_retained_context(
        Some(b"work-9"),
        Some(&max),
        false
    ));
    assert!(!lifecycle_retained_context(Some(b"work-9"), None, true));
    assert!(!lifecycle_retained_context(None, Some(b"sand_8"), true));
    assert!(!lifecycle_retained_context(
        Some(b"work-9"),
        Some(b"."),
        false
    ));
    assert!(!lifecycle_retained_context(Some(b""), None, false));
    assert!(!lifecycle_retained_context(None, Some(&oversized), false));
    assert!(lifecycle_retained_context(None, None, true));
}

#[test]
fn repository_location_keeps_the_original_source_and_identity() {
    use cma_sandbox_ops::lifecycle_repository_location_rules::{
        lifecycle_repository_location, LifecycleRepository, LifecycleRepositoryLocation::*,
    };
    use cma_sandbox_ops::lifecycle_setup_rules::SetupBehavior::*;

    let repository = LifecycleRepository {
        url: "https://github.com/owner/project",
        reference: Some("commit"),
        connection: Some("connection"),
        operation_present: false,
    };
    let location = |behavior, source, initial| {
        lifecycle_repository_location(behavior, source, initial, "operation")
    };
    assert_eq!(
        location(PublicRepository, Some(repository), true),
        PublicSnapshot {
            url: repository.url,
            commit: "commit",
            operation_id: "operation"
        },
    );
    assert_eq!(location(PublicRepository, None, true), Unavailable);
    assert_eq!(
        location(
            PublicRepository,
            Some(LifecycleRepository {
                reference: None,
                ..repository
            }),
            true
        ),
        Unavailable,
    );
    let connected = ConnectedSnapshot {
        url: repository.url,
        reference: repository.reference,
        connection: repository.connection,
    };
    assert_eq!(
        location(PromptRepository, Some(repository), true),
        connected
    );
    assert_eq!(
        location(
            Legacy,
            Some(LifecycleRepository {
                operation_present: true,
                ..repository
            }),
            false
        ),
        connected,
    );
    assert_eq!(
        location(Legacy, Some(repository), false),
        LegacyRepository {
            url: repository.url,
            reference: repository.reference
        },
    );
    assert_eq!(
        location(ManagedRepository, Some(repository), false),
        Directory("workspace")
    );
    assert_eq!(
        location(RepositoryChoice, None, false),
        Directory("workspace")
    );
}

#[test]
fn profile_modes_keep_defaults_overrides_and_first_refusal() {
    use cma_sandbox_domain::profiles::{PermissionLevel::*, ThinkingEffort::*};
    use cma_sandbox_ops::lifecycle_profile_defaults_rules::{
        lifecycle_profile_modes, LifecycleProfileModeError::*,
    };
    use cma_sandbox_ops::lifecycle_setup_rules::SetupBehavior::*;

    assert_eq!(
        lifecycle_profile_modes(Legacy, None, None),
        Ok((Medium, Guarded))
    );
    for behavior in [
        PromptRepository,
        ManagedRepository,
        RepositoryChoice,
        PublicRepository,
    ] {
        assert_eq!(
            lifecycle_profile_modes(behavior, None, None),
            Ok((High, Autonomous))
        );
    }
    for (name, effort) in [
        ("minimal", Minimal),
        ("low", Low),
        ("medium", Medium),
        ("high", High),
        ("x_high", XHigh),
    ] {
        assert_eq!(
            lifecycle_profile_modes(Legacy, Some(name), Some("autonomous")),
            Ok((effort, Autonomous))
        );
    }
    assert_eq!(
        lifecycle_profile_modes(PromptRepository, Some("low"), Some("guarded")),
        Ok((Low, Guarded))
    );
    assert_eq!(
        lifecycle_profile_modes(Legacy, Some("HIGH"), Some("wrong")),
        Err(Reasoning("HIGH"))
    );
    assert_eq!(
        lifecycle_profile_modes(Legacy, Some("high"), Some("Guarded")),
        Err(Permission("Guarded"))
    );
    assert_eq!(
        lifecycle_profile_modes(Legacy, None, Some("")),
        Err(Permission(""))
    );
}

#[test]
fn profile_model_only_defaults_for_current_requests() {
    use cma_sandbox_ops::lifecycle_profile_defaults_rules::lifecycle_profile_model;
    use cma_sandbox_ops::lifecycle_setup_rules::SetupBehavior::*;

    assert_eq!(lifecycle_profile_model(Legacy, None), None);
    assert_eq!(
        lifecycle_profile_model(Legacy, Some("explicit")),
        Some("explicit")
    );
    for behavior in [
        PromptRepository,
        ManagedRepository,
        RepositoryChoice,
        PublicRepository,
    ] {
        assert_eq!(lifecycle_profile_model(behavior, None), Some("gpt-6"));
        assert_eq!(lifecycle_profile_model(behavior, Some("")), Some(""));
    }
}
