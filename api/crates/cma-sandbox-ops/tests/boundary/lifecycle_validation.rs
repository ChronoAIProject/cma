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

#[test]
fn task_repository_segment_refuses_dot_metadata_and_non_grammar() {
    use cma_sandbox_ops::lifecycle_repository_source_rules::lifecycle_task_repository_segment;

    for valid in ["x", "agent-log.v1", "up_stream", "...", "9"] {
        assert!(lifecycle_task_repository_segment(valid));
    }
    for invalid in ["", ".", "..", ".git", "org/repo", "é", "a%20b", "z z"] {
        assert!(!lifecycle_task_repository_segment(invalid));
    }
}

#[test]
fn repository_source_uses_both_actual_segments() {
    use cma_sandbox_ops::lifecycle_repository_source_rules::{
        lifecycle_repository_source, RepositorySource,
    };

    let source = RepositorySource {
        scheme: "https",
        host: Some("github.com"),
        username: "",
        password: false,
        port: false,
        query: false,
        fragment: false,
        segments: &["owner", "repo"],
    };
    assert!(lifecycle_repository_source(source, true));
    assert!(lifecycle_repository_source(source, false));
    for source in [
        RepositorySource {
            segments: &[".git", "repo"],
            ..source
        },
        RepositorySource {
            segments: &["owner", ".git"],
            ..source
        },
    ] {
        assert!(!lifecycle_repository_source(source, true));
        assert!(lifecycle_repository_source(source, false));
    }
    for source in [
        RepositorySource {
            scheme: "http",
            ..source
        },
        RepositorySource {
            host: None,
            ..source
        },
        RepositorySource {
            host: Some("github.com.example"),
            ..source
        },
        RepositorySource {
            username: "user",
            ..source
        },
        RepositorySource {
            password: true,
            ..source
        },
        RepositorySource {
            port: true,
            ..source
        },
        RepositorySource {
            query: true,
            ..source
        },
        RepositorySource {
            fragment: true,
            ..source
        },
        RepositorySource {
            segments: &["owner"],
            ..source
        },
        RepositorySource {
            segments: &["owner", "repo", "extra"],
            ..source
        },
    ] {
        assert!(!lifecycle_repository_source(source, false));
        assert!(!lifecycle_repository_source(source, true));
    }
}

#[test]
fn checkout_ref_keeps_legacy_text_and_excludes_task_syntax() {
    use cma_sandbox_ops::lifecycle_repository_source_rules::lifecycle_checkout_ref;

    let max = "a".repeat(255);
    let oversized = "a".repeat(256);
    assert!(lifecycle_checkout_ref(&max, true));
    assert!(!lifecycle_checkout_ref(&oversized, false));
    for accepted in ["release/v2", "éclair", ".topic", "tag@next", "topic{next"] {
        assert!(lifecycle_checkout_ref(accepted, true));
    }
    for legacy_only in ["--head", "a..b", "a@{b", "a b", "a\u{2003}b", "a~^:?*[\\b"] {
        assert!(lifecycle_checkout_ref(legacy_only, false));
        assert!(!lifecycle_checkout_ref(legacy_only, true));
    }
    for refused in ["", "a\0b", "a\u{7f}b", "a\u{85}b"] {
        assert!(!lifecycle_checkout_ref(refused, false));
        assert!(!lifecycle_checkout_ref(refused, true));
    }
}

#[test]
fn lifecycle_text_id_preserves_unicode_and_control_policy() {
    use cma_sandbox_ops::lifecycle_service_selection_rules::lifecycle_text_id;
    assert!(!lifecycle_text_id("", false));
    assert!(!lifecycle_text_id("\u{2003}\t", false));
    assert!(lifecycle_text_id("a\0b", false));
    assert!(!lifecycle_text_id("a\0b", true));
    assert!(!lifecycle_text_id("a\u{85}b", true));
    assert!(lifecycle_text_id(" service é ", true));
    assert!(lifecycle_text_id(&"é".repeat(128), true));
    assert!(!lifecycle_text_id(&"é".repeat(129), true));
}

#[test]
fn service_roster_keeps_baseline_order_and_legacy_duplicates() {
    use cma_sandbox_ops::lifecycle_service_selection_rules::{
        lifecycle_services, LifecycleServiceError::*,
    };
    use cma_sandbox_ops::lifecycle_setup_rules::SetupBehavior::*;
    let baseline = ["base", "BASE", "base"];
    let requested = ["base", "first", "second", "first", "second", "FIRST"];
    assert_eq!(
        lifecycle_services(PromptRepository, &baseline, &requested),
        Ok(vec!["base", "BASE", "base", "first", "second", "FIRST"]),
    );
    assert_eq!(
        lifecycle_services(Legacy, &baseline, &requested),
        Ok(requested.to_vec())
    );
    assert_eq!(
        lifecycle_services(Legacy, &baseline, &["valid", "", "later"]),
        Err(Invalid)
    );
    assert_eq!(
        lifecycle_services(PublicRepository, &baseline, &["ok", "bad\0"]),
        Err(Invalid)
    );
    assert_eq!(
        lifecycle_services(PromptRepository, &baseline, &["first"; 64]),
        Ok(vec!["base", "BASE", "base", "first"])
    );
    assert_eq!(
        lifecycle_services(PromptRepository, &baseline, &[""; 65]),
        Err(Limit)
    );
}

#[test]
fn creation_refusal_keeps_store_revision_conflict_distinct() {
    use cma_sandbox_ops::lifecycle_creation_refusal_rules::{
        lifecycle_creation_refusal, LifecycleAdmissionFailure as Input,
        LifecycleCreationRefusal as Output,
    };
    use cma_types::StoreError;

    assert_eq!(
        lifecycle_creation_refusal(Input::AdmissionPaused),
        Output::AdmissionPaused
    );
    assert_eq!(
        lifecycle_creation_refusal(Input::HomeCapacity),
        Output::HomeCapacity
    );
    assert_eq!(
        lifecycle_creation_refusal(Input::StaleReleasedRuntime),
        Output::Unavailable
    );
    for error in [
        StoreError::Unavailable("offline".into()),
        StoreError::Malformed("invalid record".into()),
        StoreError::ReferenceUnavailable("missing reference".into()),
    ] {
        assert_eq!(
            lifecycle_creation_refusal(Input::Store(&error)),
            Output::Unavailable
        );
    }
    for error in [
        StoreError::RevisionConflict {
            expected: 8,
            actual: 9,
        },
        StoreError::RevisionConflict {
            expected: 9,
            actual: 8,
        },
    ] {
        assert_eq!(
            lifecycle_creation_refusal(Input::Store(&error)),
            Output::Conflict("idempotency key was already used for a different lifecycle request"),
        );
    }
}

#[test]
fn request_name_checks_both_utf8_and_scalar_edges() {
    use cma_sandbox_ops::lifecycle_request_text_rules::lifecycle_request_name;

    for valid in ["Alice & Bob".to_owned(), "a".repeat(64), "é".repeat(40)] {
        assert!(lifecycle_request_name(&valid));
    }
    for invalid in [
        "".to_owned(),
        " leading".to_owned(),
        "trailing\u{2003}".to_owned(),
        "bad\0name".to_owned(),
        "bad\u{9f}name".to_owned(),
        "a".repeat(65),
        "é".repeat(41),
    ] {
        assert!(!lifecycle_request_name(&invalid));
    }
}

#[test]
fn request_message_checks_utf8_bytes_and_unicode_blankness() {
    use cma_sandbox_ops::lifecycle_request_text_rules::lifecycle_request_message;

    assert!(lifecycle_request_message(None, 0));
    assert!(!lifecycle_request_message(Some(""), 0));
    assert!(!lifecycle_request_message(Some(" \u{2003}"), 8));
    assert!(!lifecycle_request_message(Some("é"), 1));
    assert!(lifecycle_request_message(Some("é"), 2));
    assert!(lifecycle_request_message(Some(" a"), 2));
}

#[test]
fn credential_refusal_retains_exact_services_and_setup_spelling() {
    use cma_sandbox_ops::lifecycle_connection_refusal_rules::LifecycleConnectionFailure::*;
    use cma_sandbox_ops::lifecycle_connection_refusal_rules::{
        lifecycle_connection_refusal, LifecycleConnectionRefusal as Output,
    };
    use cma_types::ServiceId;

    let services = vec![
        ServiceId::new("z"),
        ServiceId::new("a"),
        ServiceId::new("z"),
    ];
    assert_eq!(
        lifecycle_connection_refusal(ConnectionsRequired(services.clone())),
        Output::Services(services),
    );
    assert_eq!(
        lifecycle_connection_refusal(ConnectionsRequired(vec![])),
        Output::Services(vec![]),
    );
    assert_eq!(
        lifecycle_connection_refusal(SetupRequired),
        Output::Setup("cma-credentials")
    );
    assert_eq!(
        lifecycle_connection_refusal(Unavailable("internal".into())),
        Output::Unavailable
    );
}

#[test]
fn profile_refusal_keeps_only_the_existing_details() {
    use cma_sandbox_ops::lifecycle_profile_refusal_rules::{
        lifecycle_profile_refusal, LifecycleProfileFailure as Input,
        LifecycleProfileRefusal as Output, LifecycleProfileStoreFailure::*,
    };

    assert_eq!(
        lifecycle_profile_refusal(Input::<&str>::Forbidden),
        Output::Forbidden
    );
    assert_eq!(
        lifecycle_profile_refusal(Input::Conflict("conflict")),
        Output::Conflict("conflict")
    );
    assert_eq!(
        lifecycle_profile_refusal(Input::Invalid("input")),
        Output::Invalid("input")
    );
    assert_eq!(
        lifecycle_profile_refusal(Input::Store(Unavailable, "hidden")),
        Output::Unavailable
    );
    for store in [
        NotFound,
        Duplicate,
        Conflict,
        ReferenceUnavailable,
        Protected,
        Corrupt,
        Validation,
    ] {
        assert_eq!(
            lifecycle_profile_refusal(Input::Store(store, "original")),
            Output::Invalid("original")
        );
    }
}

#[test]
fn resource_refusals_preserve_quota_and_exact_public_families() {
    use cma_sandbox_ops::lifecycle_resource_refusal_rules::{
        lifecycle_agent_refusal, lifecycle_sandbox_refusal, lifecycle_workspace_refusal,
        LifecycleAgentFailure as Agent, LifecycleResourceRefusal as Public,
        LifecycleSandboxFailure as Sandbox, LifecycleSandboxRefusal as SandboxPublic,
        LifecycleWorkspaceFailure as Workspace,
    };

    assert_eq!(
        lifecycle_sandbox_refusal(Sandbox::<u8, _>::SandboxLimitReached {
            limit: 32,
            live: 41,
            usage: "original",
        }),
        SandboxPublic::Limit {
            limit: 32,
            live: 41,
            usage: "original"
        },
    );
    assert_eq!(
        lifecycle_sandbox_refusal(Sandbox::<_, ()>::NotFound("original")),
        SandboxPublic::Resource(Public::Conflict("original"))
    );
    assert_eq!(
        lifecycle_sandbox_refusal(Sandbox::<_, ()>::InvalidServiceAccess("original")),
        SandboxPublic::Resource(Public::Invalid("original"))
    );
    assert_eq!(
        lifecycle_sandbox_refusal(Sandbox::<(), ()>::InvalidState),
        SandboxPublic::Resource(Public::Unavailable)
    );
    assert_eq!(
        lifecycle_workspace_refusal(Workspace::<()>::NotFound),
        Public::Forbidden
    );
    assert_eq!(
        lifecycle_workspace_refusal(Workspace::SandboxNotReady("original")),
        Public::Conflict("original")
    );
    assert_eq!(
        lifecycle_workspace_refusal(Workspace::<()>::RemovalSandboxPaused),
        Public::Unavailable
    );
    assert_eq!(
        lifecycle_workspace_refusal(Workspace::InvalidProfile("original")),
        Public::Invalid("original")
    );
    assert_eq!(
        lifecycle_agent_refusal(Agent::<()>::Forbidden),
        Public::Forbidden
    );
    assert_eq!(
        lifecycle_agent_refusal(Agent::<()>::NotFound),
        Public::Unavailable
    );
    assert_eq!(
        lifecycle_agent_refusal(Agent::WorkConflict("original")),
        Public::Conflict("original")
    );
    assert_eq!(
        lifecycle_agent_refusal(Agent::<()>::InvalidRequest("raw detail".into())),
        Public::InvalidDetail("raw detail".into())
    );
}

#[test]
fn skill_roster_keeps_the_original_versions_and_checks_later_entries() {
    use cma_sandbox_ops::lifecycle_request_identity_rules::{
        lifecycle_skill_roster, LifecycleSkillRequest,
    };

    let skills = [
        LifecycleSkillRequest {
            id: "same",
            version: Some("v1"),
        },
        LifecycleSkillRequest {
            id: "another",
            version: Some(""),
        },
        LifecycleSkillRequest {
            id: "same",
            version: None,
        },
    ];
    let valid = lifecycle_skill_roster(&skills).expect("three original skills");
    assert_eq!(valid, &skills);
    assert_eq!(lifecycle_skill_roster(&[]), Some(&[][..]));
    assert!(lifecycle_skill_roster(&[
        skills[0],
        LifecycleSkillRequest {
            id: " \u{2003}",
            version: Some("v2"),
        }
    ])
    .is_none());
}

#[test]
fn optional_ids_keep_absence_and_reject_empty_or_invalid_input() {
    use cma_sandbox_ops::lifecycle_request_identity_rules::{
        lifecycle_connection_request_id, lifecycle_image_request_id,
    };

    assert!(lifecycle_image_request_id(None));
    assert!(lifecycle_image_request_id(Some("release")));
    assert!(!lifecycle_image_request_id(Some("")));
    assert!(!lifecycle_image_request_id(Some(&"a".repeat(257))));
    assert!(lifecycle_connection_request_id(None));
    assert!(lifecycle_connection_request_id(Some(b"connection-a")));
    assert!(!lifecycle_connection_request_id(Some(b".")));
    assert!(!lifecycle_connection_request_id(Some(b"")));
    assert!(!lifecycle_connection_request_id(Some(&[b'a'; 129])));
}

#[test]
fn public_preflight_uses_the_exact_runtime_image_roster() {
    use cma_sandbox_ops::lifecycle_public_repository_rules::lifecycle_public_image_allocation;

    let images = ["prior", "admitted", "trailing"];
    let allowed = |writer, managed, image, roster| {
        lifecycle_public_image_allocation(writer, managed, image, roster)
    };
    assert!(allowed(
        Some(true),
        Some(true),
        Some("admitted"),
        Some(&images)
    ));
    assert!(!allowed(
        Some(true),
        Some(true),
        Some("Admitted"),
        Some(&images)
    ));
    assert!(!allowed(None, Some(true), Some("admitted"), Some(&images)));
    assert!(!allowed(
        Some(true),
        Some(false),
        Some("admitted"),
        Some(&images)
    ));
    assert!(!allowed(Some(true), Some(true), None, Some(&images)));
    assert!(!allowed(Some(true), Some(true), Some("admitted"), None));
    assert!(!allowed(
        Some(true),
        Some(true),
        Some("admitted"),
        Some(&[])
    ));
}

#[test]
fn public_preflight_requires_both_original_pin_fields() {
    use cma_sandbox_ops::lifecycle_public_repository_rules::{
        lifecycle_public_pin_matches, LifecyclePublicPin, LifecyclePublicResolution::*,
    };

    let pin = LifecyclePublicPin {
        url: "original",
        commit: "recorded",
    };
    assert!(lifecycle_public_pin_matches(pin, Resolved(pin)));
    assert!(!lifecycle_public_pin_matches(
        pin,
        Resolved(LifecyclePublicPin {
            url: "other",
            ..pin
        })
    ));
    assert!(!lifecycle_public_pin_matches(
        pin,
        Resolved(LifecyclePublicPin {
            commit: "other",
            ..pin
        })
    ));
    assert!(!lifecycle_public_pin_matches(pin, TimedOut));
    assert!(!lifecycle_public_pin_matches(pin, Unavailable));
}

#[test]
fn public_preflight_retains_exactly_one_owned_allocation_across_pages() {
    use cma_sandbox_ops::lifecycle_public_repository_rules::{
        lifecycle_public_owned_allocation, LifecyclePublicOwnedAllocation::*,
        LifecyclePublicOwnedSandbox,
    };

    let owned = LifecyclePublicOwnedSandbox {
        id: "sbx_same",
        lifecycle_operation: Some("operation"),
    };
    let manual = LifecyclePublicOwnedSandbox {
        id: "sbx_manual",
        lifecycle_operation: None,
    };
    let foreign = LifecyclePublicOwnedSandbox {
        id: "sbx_foreign",
        lifecycle_operation: Some("other"),
    };
    assert_eq!(
        lifecycle_public_owned_allocation("operation", None, &[manual, foreign]),
        Absent
    );
    assert_eq!(
        lifecycle_public_owned_allocation("operation", None, &[manual, foreign, owned]),
        Found("sbx_same")
    );
    assert_eq!(
        lifecycle_public_owned_allocation("operation", Some("sbx_previous"), &[manual, foreign]),
        Found("sbx_previous")
    );
    assert_eq!(
        lifecycle_public_owned_allocation("operation", Some("sbx_previous"), &[manual, owned]),
        Duplicate
    );
    assert_eq!(
        lifecycle_public_owned_allocation("operation", None, &[owned, foreign, owned]),
        Duplicate
    );
    assert_eq!(
        lifecycle_public_owned_allocation("operation", Some("sbx_previous"), &[]),
        Found("sbx_previous")
    );
}

#[tokio::test]
async fn public_preflight_reads_owner_pages_until_end_or_duplicate() {
    use cma_sandbox_ops::lifecycle_public_repository::public_repository_allocation;
    use cma_sandbox_ops::lifecycle_public_repository_rules::LifecyclePublicOwnedSandbox;

    let matching = ("owned", Some("operation"));
    let unrelated = ("foreign", Some("other"));
    let manual = ("manual", None);
    for (second, expected) in [
        (Ok(unrelated), Ok(Some("owned".to_owned()))),
        (Ok(matching), Err("duplicate")),
        (Err("store"), Err("store")),
    ] {
        let mut calls = Vec::new();
        let selection = public_repository_allocation(
            "operation",
            "duplicate",
            async |cursor: Option<String>| {
                calls.push(cursor.clone());
                match cursor.as_deref() {
                    None => Ok((vec![manual, matching], Some("page2".into()))),
                    Some("page2") => Ok((vec![second?], Some("last".into()))),
                    Some("last") => Ok((vec![unrelated], None)),
                    _ => panic!("unexpected cursor {cursor:?}"),
                }
            },
            |row: &(&str, Option<&str>)| LifecyclePublicOwnedSandbox {
                id: row.0,
                lifecycle_operation: row.1,
            },
        )
        .await;
        assert_eq!(selection, expected);
        let mut expected_calls = vec![None, Some("page2".into())];
        if expected.is_ok() {
            expected_calls.push(Some("last".into()));
        }
        assert_eq!(calls, expected_calls);
    }
}

#[tokio::test(start_paused = true)]
async fn public_retry_waits_or_marks_before_applying_the_original_pin() {
    use cma_sandbox_ops::lifecycle_public_repository::{
        public_repository_retry, LifecyclePublicRequest, LifecyclePublicRetry::*,
    };
    use cma_sandbox_ops::lifecycle_public_repository_rules::LifecyclePublicPin;
    use std::{cell::RefCell, future, time::Duration};

    fn raw_pin<'a>(value: &'a (&'static str, &'static str)) -> LifecyclePublicPin<'a> {
        LifecyclePublicPin {
            url: value.0,
            commit: value.1,
        }
    }

    let cases = [
        (
            None,
            Some("sandbox"),
            Ok(None),
            true,
            Some(Ok(("url", "commit"))),
            Ok(MissingTask),
            &[][..],
        ),
        (
            Some("task"),
            Some("sandbox"),
            Ok(None),
            true,
            Some(Ok(("url", "commit"))),
            Ok(Apply(None)),
            &[][..],
        ),
        (
            Some("task"),
            None,
            Ok(Some("recovered")),
            false,
            None,
            Ok(Apply(Some("recovered".into()))),
            &["recover", "mark"][..],
        ),
        (
            Some("task"),
            None,
            Ok(Some("refused")),
            false,
            None,
            Err("mark refused"),
            &["recover", "mark"][..],
        ),
        (
            Some("task"),
            None,
            Err("store"),
            true,
            None,
            Err("store"),
            &["recover"][..],
        ),
        (
            Some("task"),
            None,
            Ok(None),
            false,
            None,
            Ok(Wait),
            &["recover", "enabled"][..],
        ),
        (
            Some("task"),
            None,
            Ok(None),
            true,
            Some(Ok(("url", "commit"))),
            Ok(Apply(None)),
            &["recover", "enabled", "resolve"][..],
        ),
        (
            Some("task"),
            None,
            Ok(None),
            true,
            Some(Ok(("url", "wrong"))),
            Ok(Wait),
            &["recover", "enabled", "resolve"][..],
        ),
        (
            Some("task"),
            None,
            Ok(None),
            true,
            Some(Ok(("other", "commit"))),
            Ok(Wait),
            &["recover", "enabled", "resolve"][..],
        ),
        (
            Some("task"),
            None,
            Ok(None),
            true,
            Some(Err("provider")),
            Ok(Wait),
            &["recover", "enabled", "resolve"][..],
        ),
        (
            Some("task"),
            None,
            Ok(None),
            true,
            None,
            Ok(Wait),
            &["recover", "enabled", "resolve"][..],
        ),
    ];
    for (task, sandbox, recovered, enabled, observed, wanted, order) in cases {
        let calls = RefCell::new(Vec::new());
        let before = tokio::time::Instant::now();
        let got = public_repository_retry(
            LifecyclePublicRequest { task, sandbox },
            LifecyclePublicPin {
                url: "url",
                commit: "commit",
            },
            async || {
                calls.borrow_mut().push("recover");
                recovered.map(|id| id.map(str::to_owned))
            },
            async |id: &str| {
                assert_eq!(Some(id), recovered.unwrap());
                calls.borrow_mut().push("mark");
                if id == "refused" {
                    Err("mark refused")
                } else {
                    Ok(())
                }
            },
            || {
                calls.borrow_mut().push("enabled");
                enabled
            },
            || async {
                calls.borrow_mut().push("resolve");
                match observed {
                    Some(reply) => reply,
                    None => future::pending().await,
                }
            },
            raw_pin,
        )
        .await;
        assert_eq!(got, wanted);
        assert_eq!(calls.into_inner(), order);
        if order.last() == Some(&"resolve") && observed.is_none() {
            assert_eq!(before.elapsed(), Duration::from_secs(30));
        } else {
            assert!(before.elapsed().is_zero());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn public_initial_persists_only_the_confirmed_snapshot() {
    use cma_sandbox_ops::lifecycle_public_repository::{
        public_repository_initial, LifecyclePublicRequest,
    };
    use std::{cell::RefCell, future, time::Duration};

    let exact = ("confirmed URL", "confirmed commit");
    let original = "original repository and requested reference";
    let cases = [
        (
            None,
            None,
            true,
            Some(&original),
            Some(Ok(exact)),
            true,
            Ok(()),
            Ok(None),
            &[][..],
        ),
        (
            Some("task"),
            Some("existing"),
            true,
            Some(&original),
            Some(Ok(exact)),
            true,
            Ok(()),
            Ok(None),
            &[][..],
        ),
        (
            Some("task"),
            None,
            false,
            Some(&original),
            Some(Ok(exact)),
            true,
            Ok(()),
            Ok(None),
            &[][..],
        ),
        (
            Some("task"),
            None,
            true,
            None,
            Some(Ok(exact)),
            true,
            Ok(()),
            Err("no repository"),
            &[][..],
        ),
        (
            Some("task"),
            None,
            true,
            Some(&original),
            Some(Err("resolve")),
            true,
            Ok(()),
            Ok(None),
            &["resolve"][..],
        ),
        (
            Some("task"),
            None,
            true,
            Some(&original),
            None,
            true,
            Ok(()),
            Ok(None),
            &["resolve"][..],
        ),
        (
            Some("task"),
            None,
            true,
            Some(&original),
            Some(Ok(exact)),
            false,
            Ok(()),
            Ok(None),
            &["resolve", "archive"][..],
        ),
        (
            Some("task"),
            None,
            true,
            Some(&original),
            Some(Ok(exact)),
            true,
            Err("pin refused"),
            Err("pin refused"),
            &["resolve", "archive", "persist"][..],
        ),
        (
            Some("task"),
            None,
            true,
            Some(&original),
            Some(Ok(exact)),
            true,
            Ok(()),
            Ok(Some(exact)),
            &["resolve", "archive", "persist"][..],
        ),
    ];
    for (task, sandbox, enabled, repository, observed, archive_valid, saved, wanted, order) in cases
    {
        let calls = RefCell::new(Vec::new());
        let before = tokio::time::Instant::now();
        let got = public_repository_initial(
            LifecyclePublicRequest { task, sandbox },
            enabled,
            repository,
            "no repository",
            |request: &&str| {
                assert_eq!(*request, original);
                async {
                    calls.borrow_mut().push("resolve");
                    match observed {
                        Some(reply) => reply,
                        None => future::pending().await,
                    }
                }
            },
            |pin| {
                assert_eq!(pin, exact);
                calls.borrow_mut().push("archive");
                archive_valid.then_some(pin)
            },
            async |pin: &(&str, &str)| {
                assert_eq!(*pin, exact);
                calls.borrow_mut().push("persist");
                saved
            },
        )
        .await;
        assert_eq!(got, wanted);
        assert_eq!(calls.into_inner(), order);
        if observed.is_none() {
            assert_eq!(before.elapsed(), Duration::from_secs(30));
        } else {
            assert!(before.elapsed().is_zero());
        }
    }
}

#[test]
fn public_pin_application_uses_the_original_snapshot() {
    use cma_sandbox_ops::lifecycle_public_repository_rules::{
        lifecycle_public_pin_application, LifecyclePublicPin,
    };
    let pin = LifecyclePublicPin {
        url: "url",
        commit: "exact commit",
    };
    assert_eq!(lifecycle_public_pin_application(pin, true, true), Some(pin));
    assert_eq!(lifecycle_public_pin_application(pin, true, false), None);
    assert_eq!(lifecycle_public_pin_application(pin, false, true), None);
    assert_eq!(lifecycle_public_pin_application(pin, false, false), None);
}

#[test]
fn managed_repository_pin_keeps_each_original_binding() {
    use cma_sandbox_ops::credential_material_rules::RepositoryRequirement::*;
    use cma_sandbox_ops::lifecycle_managed_repository_rules::*;
    let request = LifecycleManagedRepositoryRequest {
        owner: "owner",
        repository: "url",
        requirement: PrivateRepositoryRead,
        connection: Some("connection"),
        commit: Some("commit"),
    };
    let retained = LifecycleManagedRepositoryPin {
        owner: "owner",
        repository: "url",
        requirement: PrivateRepositoryRead,
        service: "api-github",
        connection: "connection",
        commit: "commit",
    };
    assert!(lifecycle_managed_repository_matches(request, None));
    assert!(lifecycle_managed_repository_matches(
        request,
        Some(retained)
    ));
    assert!(lifecycle_managed_repository_matches(
        LifecycleManagedRepositoryRequest {
            connection: None,
            ..request
        },
        Some(retained)
    ));
    assert!(!lifecycle_managed_repository_matches(
        LifecycleManagedRepositoryRequest {
            commit: None,
            ..request
        },
        Some(retained)
    ));
    for damaged in [
        LifecycleManagedRepositoryPin {
            owner: "someone else",
            ..retained
        },
        LifecycleManagedRepositoryPin {
            repository: "different url",
            ..retained
        },
        LifecycleManagedRepositoryPin {
            requirement: PublicRepositoryWrite,
            ..retained
        },
        LifecycleManagedRepositoryPin {
            service: "foreign service",
            ..retained
        },
        LifecycleManagedRepositoryPin {
            connection: "other connection",
            ..retained
        },
        LifecycleManagedRepositoryPin {
            commit: "wrong commit",
            ..retained
        },
    ] {
        assert!(!lifecycle_managed_repository_matches(
            request,
            Some(damaged)
        ));
    }
}

#[test]
fn managed_repository_image_uses_the_exact_qualified_source() {
    use cma_sandbox_ops::lifecycle_managed_repository_rules::*;
    use LifecycleManagedImage::*;
    let roster = ["default", "request", "retained"];
    let configured = Some(("default", &roster[..]));
    assert_eq!(
        lifecycle_managed_image(configured, None, None),
        Qualified("default")
    );
    assert_eq!(
        lifecycle_managed_image(configured, None, Some("request")),
        Qualified("request")
    );
    assert_eq!(
        lifecycle_managed_image(configured, Some("retained"), None),
        Qualified("retained")
    );
    assert_eq!(
        lifecycle_managed_image(configured, Some("retained"), Some("retained")),
        Qualified("retained")
    );
    assert_eq!(
        lifecycle_managed_image(configured, Some("retained"), Some("request")),
        Unsupported
    );
    assert_eq!(
        lifecycle_managed_image(configured, None, Some("unknown")),
        Unsupported
    );
    assert_eq!(
        lifecycle_managed_image(Some(("default", &["request"])), None, None),
        Unsupported
    );
    assert_eq!(
        lifecycle_managed_image(None, Some("retained"), Some("retained")),
        Unconfigured
    );
}

#[test]
fn repository_preflight_retains_public_and_managed_route_precedence() {
    use cma_sandbox_ops::lifecycle_managed_repository_rules::*;
    use LifecycleRepositoryMode::*;
    use LifecycleRepositoryRoute as Route;

    let base = LifecycleRepositoryPreflight {
        mode: RepositoryChoice,
        request_sandbox: false,
        request_workspace: false,
        repository: true,
        requested_operation: false,
        requested_connection: false,
        retained_public_pin: false,
        retained_managed_pin: false,
        retained_commit: false,
    };
    for (input, expected) in [
        (
            LifecycleRepositoryPreflight {
                mode: Legacy,
                ..base
            },
            Route::Skip,
        ),
        (
            LifecycleRepositoryPreflight {
                request_sandbox: true,
                ..base
            },
            Route::Skip,
        ),
        (
            LifecycleRepositoryPreflight {
                request_workspace: true,
                ..base
            },
            Route::Skip,
        ),
        (
            LifecycleRepositoryPreflight {
                repository: false,
                ..base
            },
            Route::Skip,
        ),
        (base, Route::PublicOrManaged),
        (
            LifecycleRepositoryPreflight {
                mode: PublicRepository,
                ..base
            },
            Route::PublicOrWait,
        ),
        (
            LifecycleRepositoryPreflight {
                mode: PublicRepository,
                retained_commit: true,
                ..base
            },
            Route::WaitForPublic,
        ),
        (
            LifecycleRepositoryPreflight {
                retained_commit: true,
                ..base
            },
            Route::SwitchToManaged,
        ),
        (
            LifecycleRepositoryPreflight {
                retained_public_pin: true,
                ..base
            },
            Route::RetryPublic,
        ),
        (
            LifecycleRepositoryPreflight {
                retained_public_pin: true,
                requested_connection: true,
                ..base
            },
            Route::PublicAuthorityConflict,
        ),
        (
            LifecycleRepositoryPreflight {
                retained_public_pin: true,
                requested_operation: true,
                ..base
            },
            Route::PublicAuthorityConflict,
        ),
        (
            LifecycleRepositoryPreflight {
                retained_public_pin: true,
                retained_managed_pin: true,
                ..base
            },
            Route::PublicAuthorityConflict,
        ),
        (
            LifecycleRepositoryPreflight {
                retained_public_pin: true,
                retained_commit: true,
                ..base
            },
            Route::PublicAuthorityConflict,
        ),
        (
            LifecycleRepositoryPreflight {
                mode: ManagedRepository,
                retained_public_pin: true,
                ..base
            },
            Route::PublicModeConflict,
        ),
        (
            LifecycleRepositoryPreflight {
                mode: ManagedRepository,
                ..base
            },
            Route::Managed,
        ),
        (
            LifecycleRepositoryPreflight {
                mode: PromptRepository,
                requested_connection: true,
                ..base
            },
            Route::Managed,
        ),
        (
            LifecycleRepositoryPreflight {
                mode: PromptRepository,
                retained_managed_pin: true,
                ..base
            },
            Route::Managed,
        ),
        (
            LifecycleRepositoryPreflight {
                mode: PromptRepository,
                retained_commit: true,
                ..base
            },
            Route::LegacyCommit,
        ),
    ] {
        assert_eq!(lifecycle_repository_preflight(input), expected);
    }
}

#[test]
fn legacy_repository_retains_commit_without_a_probe() {
    use cma_sandbox_ops::lifecycle_managed_repository_rules::{
        lifecycle_legacy_repository, LifecycleLegacyRepository::*,
    };
    assert_eq!(
        lifecycle_legacy_repository(false, Some("commit"), false, true),
        Skip
    );
    assert_eq!(
        lifecycle_legacy_repository(true, Some("commit"), true, false),
        ExistingCommit("commit")
    );
    assert_eq!(lifecycle_legacy_repository(true, None, true, true), Skip);
    assert_eq!(lifecycle_legacy_repository(true, None, false, false), Skip);
    assert_eq!(
        lifecycle_legacy_repository(true, None, false, true),
        Resolve
    );
}

#[test]
fn managed_repository_pin_bypasses_new_pin_feature_gate() {
    use cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_managed_repository_enabled;
    for flag in [None, Some(false), Some(true)] {
        assert!(lifecycle_managed_repository_enabled(true, flag));
    }
    assert!(lifecycle_managed_repository_enabled(false, Some(true)));
    assert!(!lifecycle_managed_repository_enabled(false, Some(false)));
    assert!(!lifecycle_managed_repository_enabled(false, None));
}

#[test]
fn managed_repository_normalizes_only_valid_object_ids() {
    use cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_normalized_commit;

    for (original, exact) in [
        (
            &b"ABCDEF0123456789abcdef0123456789ABCDEF01"[..],
            &b"abcdef0123456789abcdef0123456789abcdef01"[..],
        ),
        (
            &b"ABCDEF0123456789abcdef0123456789ABCDEF0123456789abcdef0123456789"[..],
            &b"abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"[..],
        ),
    ] {
        assert_eq!(
            lifecycle_normalized_commit(original).as_deref(),
            Some(exact)
        );
        let mut invalid = original.to_vec();
        invalid[original.len() - 1] = b'g';
        assert_eq!(lifecycle_normalized_commit(&invalid), None);
        assert_eq!(
            lifecycle_normalized_commit(&original[..original.len() - 1]),
            None
        );
    }
}

#[test]
fn managed_repository_provider_preserves_verified_and_repair_payloads() {
    use cma_sandbox_ops::lifecycle_managed_repository_rules::*;
    use LifecycleRepositoryObservation as Seen;
    use LifecycleRepositoryResponse as Reply;
    let proof = LifecycleRepositoryProof {
        commit: "commit",
        connection: "connection",
        repository: "owner/repo",
    };
    let repair = LifecycleRepositoryRepair {
        connection: "selected",
        required_scope: "repo",
        manage_url: "manage",
    };
    for (observed, expected) in [
        (Seen::Verified(proof), Reply::Publish(proof)),
        (Seen::RepositoryUnavailable, Reply::RepositoryUnavailable),
        (Seen::ReferenceUnavailable, Reply::ReferenceUnavailable),
        (Seen::MissingConnection, Reply::MissingConnection),
        (Seen::InsufficientScope(repair), Reply::Repair(repair)),
        (Seen::ScopeSatisfied, Reply::VerificationUnavailable),
        (
            Seen::VerificationUnavailable,
            Reply::VerificationUnavailable,
        ),
    ] {
        assert_eq!(lifecycle_managed_repository_response(observed), expected);
    }
}

#[test]
fn legacy_repository_provider_dispositions_are_exact() {
    use cma_sandbox_ops::lifecycle_managed_repository_rules::*;
    use LifecycleAuthoringRefusal as Refusal;
    use LifecycleAuthoringResolution as Seen;
    for observation in [
        Seen::TimedOut,
        Seen::Unavailable,
        Seen::InvalidResponse,
        Seen::InvalidQuery,
        Seen::SkillsAuthorizationRequired,
        Seen::Resolved(&[b'g'; 40]),
        Seen::Resolved(&[b'0'; 39]),
    ] {
        assert_eq!(
            lifecycle_legacy_repository_response(observation),
            Err(Refusal::VerificationUnavailable)
        );
    }
    assert_eq!(
        lifecycle_legacy_repository_response(Seen::RepositoryNotFound),
        Err(Refusal::RepositoryUnavailable)
    );
    assert_eq!(
        lifecycle_legacy_repository_response(Seen::ReferenceNotFound),
        Err(Refusal::ReferenceUnavailable)
    );
    assert_eq!(
        lifecycle_legacy_repository_response(Seen::Resolved(&[b'F'; 40])),
        Ok(vec![b'f'; 40])
    );
}

#[tokio::test]
async fn managed_repository_publication_orders_pin_before_apply() {
    use cma_sandbox_ops::lifecycle_managed_repository::publish_managed_repository;
    use cma_sandbox_ops::lifecycle_managed_repository_rules::*;
    use std::cell::RefCell;

    let original = "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF";
    let proof = LifecycleRepositoryProof {
        commit: original,
        connection: "new connection",
        repository: "new repo",
    };
    let retained = LifecycleRepositoryConnection {
        connection: "old connection",
        repository: "old repo",
    };
    let expected_new = LifecycleRepositoryConnection {
        connection: proof.connection,
        repository: proof.repository,
    };
    for (observed, existing, task, desktop, succeeds, expected) in [
        (
            proof,
            None,
            false,
            true,
            true,
            Some((
                LifecycleRepositoryPinAction::Record(expected_new),
                LifecycleRepositorySetup::RepositoryAndDesktopReady,
            )),
        ),
        (
            proof,
            None,
            false,
            false,
            true,
            Some((
                LifecycleRepositoryPinAction::Record(expected_new),
                LifecycleRepositorySetup::RepositoryReady,
            )),
        ),
        (
            proof,
            Some(retained),
            true,
            true,
            true,
            Some((
                LifecycleRepositoryPinAction::Keep(retained),
                LifecycleRepositorySetup::OriginalTask,
            )),
        ),
        (
            proof,
            Some(retained),
            false,
            false,
            false,
            Some((
                LifecycleRepositoryPinAction::Keep(retained),
                LifecycleRepositorySetup::RepositoryReady,
            )),
        ),
        (proof, None, false, false, false, None),
        (
            LifecycleRepositoryProof {
                commit: "invalid",
                ..proof
            },
            None,
            false,
            false,
            true,
            None,
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let result =
            publish_managed_repository(observed, existing, task, desktop, |commit, binding| {
                assert_eq!(commit, vec![b'f'; 40]);
                assert_eq!(binding, expected_new);
                calls.borrow_mut().push("persist");
                async move {
                    if succeeds {
                        Ok(binding)
                    } else {
                        Err("refused")
                    }
                }
            })
            .await;
        match (result, expected) {
            (Ok(Some((publication, recorded))), Some((binding, setup))) => {
                assert_eq!(publication.commit, vec![b'f'; 40]);
                assert_eq!(publication.binding, binding);
                assert_eq!(publication.setup, setup);
                assert_eq!(
                    recorded,
                    if existing.is_none() {
                        Some(expected_new)
                    } else {
                        None
                    }
                );
                calls.borrow_mut().push("apply");
            }
            (Ok(None), None) => assert_eq!(observed.commit, "invalid"),
            (Err("refused"), None) => assert!(!succeeds),
            _ => panic!("unexpected publication"),
        }
        let expected_calls = match (observed.commit == original, existing, succeeds) {
            (false, _, _) => vec![],
            (true, Some(_), _) => vec!["apply"],
            (true, None, true) => vec!["persist", "apply"],
            (true, None, false) => vec!["persist"],
        };
        assert_eq!(calls.into_inner(), expected_calls);
    }
}

#[test]
fn repository_repair_keeps_existing_github_scope() {
    use cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_repository_profile_adds_github;
    assert!(lifecycle_repository_profile_adds_github(&[]));
    assert!(lifecycle_repository_profile_adds_github(&[
        "API-GITHUB",
        "other"
    ]));
    assert!(!lifecycle_repository_profile_adds_github(&[
        "other",
        "api-github"
    ]));
    assert!(!lifecycle_repository_profile_adds_github(&[
        "api-github",
        "api-github"
    ]));
}

#[test]
fn repository_connection_repair_requires_original_error() {
    use cma_sandbox_ops::lifecycle_managed_repository_rules::*;
    use LifecycleRepositoryConnectionAction as Action;
    use LifecycleRepositoryConnectionObservation as Seen;
    for (observed, expected) in [
        (Seen::Successful, Action::Continue),
        (Seen::MissingConnections, Action::OfferRepair),
        (Seen::MissingCredentialSetup, Action::OfferRepair),
        (Seen::OtherFailure, Action::Refuse),
    ] {
        assert_eq!(lifecycle_repository_connection_action(observed), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn legacy_repository_reads_then_resolves_then_pins() {
    use cma_sandbox_ops::lifecycle_legacy_repository::legacy_repository_preflight;
    use cma_sandbox_ops::lifecycle_managed_repository_rules::{
        LifecycleAuthoringRefusal as Refusal, LifecycleAuthoringResolution as Seen,
    };
    use std::{cell::RefCell, future, time::Duration};
    const ORIGINAL: &str = "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF";

    fn observe<'a>(reply: Result<&'a &'static str, &'a &'static str>) -> Seen<'a> {
        match reply {
            Ok(commit) => Seen::Resolved(commit.as_bytes()),
            Err(_) => Seen::RepositoryNotFound,
        }
    }

    let cases = [
        (
            false,
            false,
            None,
            true,
            true,
            None,
            true,
            Ok(None),
            &[][..],
        ),
        (true, true, None, true, true, None, true, Ok(None), &[][..]),
        (
            false,
            true,
            None,
            false,
            true,
            None,
            true,
            Ok(None),
            &[][..],
        ),
        (
            true,
            true,
            Some(ORIGINAL),
            true,
            false,
            None,
            true,
            Ok(Some(vec![b'f'; 40])),
            &[][..],
        ),
        (
            false,
            true,
            Some("bad"),
            true,
            false,
            None,
            true,
            Err("unavailable"),
            &[][..],
        ),
        (
            false,
            true,
            None,
            true,
            false,
            Some(Ok(ORIGINAL)),
            true,
            Err("readiness"),
            &["read"][..],
        ),
        (
            false,
            true,
            None,
            true,
            true,
            None,
            true,
            Err("unavailable"),
            &["read", "resolve"][..],
        ),
        (
            false,
            true,
            None,
            true,
            true,
            Some(Err("provider")),
            true,
            Err("repository"),
            &["read", "resolve"][..],
        ),
        (
            false,
            true,
            None,
            true,
            true,
            Some(Ok(ORIGINAL)),
            false,
            Err("write"),
            &["read", "resolve", "persist"][..],
        ),
        (
            false,
            true,
            None,
            true,
            true,
            Some(Ok(ORIGINAL)),
            true,
            Ok(Some(vec![b'f'; 40])),
            &["read", "resolve", "persist"][..],
        ),
    ];
    for (marked, has_task, retained, provider, ready, reply, save, expected, order) in cases {
        let calls = RefCell::new(Vec::new());
        let before = tokio::time::Instant::now();
        let resolver = || async {
            calls.borrow_mut().push("resolve");
            match reply {
                Some(result) => result,
                None => future::pending().await,
            }
        };
        let result = legacy_repository_preflight(
            marked,
            has_task,
            retained,
            || async {
                calls.borrow_mut().push("read");
                if ready {
                    Ok(())
                } else {
                    Err("readiness")
                }
            },
            provider.then_some(resolver),
            observe,
            async |bytes: &[u8]| {
                assert_eq!(bytes, &[b'f'; 40]);
                calls.borrow_mut().push("persist");
                if save {
                    Ok(())
                } else {
                    Err("write")
                }
            },
            |refusal| match refusal {
                Refusal::VerificationUnavailable => "unavailable",
                Refusal::RepositoryUnavailable => "repository",
                Refusal::ReferenceUnavailable => "reference",
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(calls.into_inner(), order);
        if order.last() == Some(&"resolve") && reply.is_none() {
            assert_eq!(before.elapsed(), Duration::from_secs(8));
        } else {
            assert!(before.elapsed().is_zero());
        }
    }
}

#[test]
fn managed_repository_defaults_only_an_omitted_requirement() {
    use cma_sandbox_ops::credential_material_rules::RepositoryRequirement::*;
    use cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_repository_requirement;
    assert_eq!(
        lifecycle_repository_requirement(None),
        PrivateRepositoryRead
    );
    assert_eq!(
        lifecycle_repository_requirement(Some(PrivateRepositoryRead)),
        PrivateRepositoryRead
    );
    assert_eq!(
        lifecycle_repository_requirement(Some(PublicRepositoryWrite)),
        PublicRepositoryWrite
    );
}

#[tokio::test]
async fn managed_repository_broker_reads_only_admitted_authority() {
    use cma_sandbox_ops::credential_material_rules::RepositoryRequirement::PrivateRepositoryRead;
    use cma_sandbox_ops::lifecycle_managed_repository::{
        verify_managed_repository, LifecycleManagedRead,
    };
    use cma_sandbox_ops::lifecycle_managed_repository_rules::*;
    use std::cell::Cell;

    let authority = LifecycleManagedRepositoryRequest {
        owner: "owner",
        repository: "url",
        requirement: PrivateRepositoryRead,
        connection: None,
        commit: Some("commit"),
    };
    let pin = LifecycleManagedRepositoryPin {
        owner: "owner",
        repository: "url",
        requirement: PrivateRepositoryRead,
        service: "api-github",
        connection: "selected",
        commit: "commit",
    };
    let wrong = LifecycleManagedCredential {
        pin: LifecycleManagedRepositoryPin {
            owner: "foreign",
            ..pin
        },
        image: "retained",
    };
    let valid = LifecycleManagedCredential {
        pin,
        image: "retained",
    };
    let all = ["default", "unrelated", "retained"];
    let base = ["default"];
    let configured = Some(("default", &all[..]));
    let unsupported = Some(("default", &base[..]));
    for (retained, roster, enabled, expected) in [
        (Some(wrong), None, true, "conflict"),
        (Some(wrong), unsupported, true, "conflict"),
        (Some(valid), None, true, "unavailable"),
        (Some(valid), unsupported, true, "unsupported"),
        (Some(valid), configured, false, "unavailable"),
        (Some(valid), configured, true, "retained"),
        (None, configured, true, "default"),
    ] {
        let observed = Cell::new(None);
        let broker = |selected| {
            observed.set(Some(selected));
            async { "provider reply" }
        };
        let result =
            verify_managed_repository(authority, retained, roster, None, enabled.then_some(broker))
                .await;
        let route = match result {
            LifecycleManagedRead::AuthorityConflict => "conflict",
            LifecycleManagedRead::VerificationUnavailable => "unavailable",
            LifecycleManagedRead::RuntimeUnsupported => "unsupported",
            LifecycleManagedRead::Observed { image, observation } => {
                assert_eq!(observation, "provider reply");
                image
            }
        };
        assert_eq!(route, expected);
        match expected {
            "retained" => assert_eq!(observed.get(), Some(Some("selected"))),
            "default" => assert_eq!(observed.get(), Some(None)),
            _ => assert_eq!(observed.get(), None),
        }
    }
}

#[tokio::test]
async fn repository_mode_dispatch_keeps_provider_order() {
    use cma_sandbox_ops::lifecycle_managed_repository::{
        drive_repository_preflight, LifecycleRepositoryConflict as Conflict,
        LifecycleRepositoryNext as Next,
    };
    use cma_sandbox_ops::lifecycle_managed_repository_rules::{
        LifecycleRepositoryMode as Mode, LifecycleRepositoryPreflight,
    };
    let base = LifecycleRepositoryPreflight {
        mode: Mode::RepositoryChoice,
        request_sandbox: false,
        request_workspace: false,
        repository: true,
        requested_operation: false,
        requested_connection: false,
        retained_public_pin: false,
        retained_managed_pin: false,
        retained_commit: false,
    };
    for (facts, provider, expected, effect, order) in [
        (base, Ok(true), Ok(None), None, &["public"][..]),
        (
            base,
            Ok(false),
            Ok(None),
            Some(Next::ChooseManaged),
            &["public", "execute"][..],
        ),
        (
            base,
            Err("provider"),
            Err("provider"),
            None,
            &["public"][..],
        ),
        (
            LifecycleRepositoryPreflight {
                mode: Mode::PublicRepository,
                ..base
            },
            Ok(false),
            Ok(None),
            Some(Next::Wait),
            &["public", "execute"][..],
        ),
        (
            LifecycleRepositoryPreflight {
                mode: Mode::PublicRepository,
                retained_commit: true,
                ..base
            },
            Ok(true),
            Ok(None),
            Some(Next::Wait),
            &["execute"][..],
        ),
        (
            LifecycleRepositoryPreflight {
                retained_public_pin: true,
                ..base
            },
            Ok(true),
            Ok(None),
            Some(Next::RetryPublic),
            &["execute"][..],
        ),
        (
            LifecycleRepositoryPreflight {
                retained_public_pin: true,
                requested_connection: true,
                ..base
            },
            Ok(true),
            Ok(Some(Conflict::SelectedAuthority)),
            None,
            &[][..],
        ),
        (
            LifecycleRepositoryPreflight {
                retained_public_pin: true,
                mode: Mode::ManagedRepository,
                ..base
            },
            Ok(true),
            Ok(Some(Conflict::RetainedPublicMode)),
            None,
            &[][..],
        ),
        (
            LifecycleRepositoryPreflight {
                mode: Mode::ManagedRepository,
                ..base
            },
            Ok(true),
            Ok(None),
            Some(Next::Managed),
            &["execute"][..],
        ),
        (
            LifecycleRepositoryPreflight {
                mode: Mode::PromptRepository,
                ..base
            },
            Ok(true),
            Ok(None),
            Some(Next::LegacyCommit),
            &["execute"][..],
        ),
    ] {
        let mut calls = Vec::new();
        let result = drive_repository_preflight(
            &mut calls,
            facts,
            async |calls: &mut Vec<&str>| {
                calls.push("public");
                provider
            },
            async |calls: &mut Vec<&str>, observed| {
                assert_eq!(Some(observed), effect);
                calls.push("execute");
                Ok(())
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(&calls, order);
    }
}

#[test]
fn canary_write_refusals_keep_the_original_public_dispositions() {
    use cma_sandbox_ops::runtime_canary_admission_rules::{
        runtime_canary_write_refusal, RuntimeCanaryRefusal as Refusal,
        RuntimeCanaryWriteFailure as Failure,
    };
    for (observed, expected) in [
        (Failure::Closed, Refusal::Closed),
        (Failure::Refused, Refusal::Conflict),
        (Failure::OwnerUnavailable, Refusal::Forbidden),
        (Failure::Store, Refusal::Unavailable),
        (Failure::Driver, Refusal::Unavailable),
        (Failure::Unresolved, Refusal::Unavailable),
    ] {
        assert_eq!(runtime_canary_write_refusal(observed), expected);
    }
}

#[tokio::test]
async fn canary_replay_resumes_exact_operation_before_scheduling() {
    use cma_sandbox_ops::runtime_canary_admission::dispatch_runtime_canary;
    use cma_sandbox_ops::runtime_canary_admission_rules::RuntimeCanaryRedemption::{
        Created, Retained,
    };
    use std::cell::RefCell;

    for (redemption, accepted, expected, order) in [
        (
            Created("fresh"),
            true,
            Ok("fresh"),
            &["created", "schedule:fresh"][..],
        ),
        (
            Retained("recorded"),
            true,
            Ok("recorded"),
            &["resume:recorded", "schedule:recorded"][..],
        ),
        (
            Retained("recorded"),
            false,
            Err("refused"),
            &["resume:recorded"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let result = dispatch_runtime_canary(
            redemption,
            || calls.borrow_mut().push("created".into()),
            async |id: &str| {
                calls.borrow_mut().push(format!("resume:{id}"));
                if accepted {
                    Ok(())
                } else {
                    Err("refused")
                }
            },
            |id| calls.borrow_mut().push(format!("schedule:{id}")),
        )
        .await;
        assert_eq!(result.as_deref().map_err(|error| *error), expected);
        assert_eq!(calls.into_inner(), order);
    }
}

#[test]
fn canary_scope_admits_only_the_exact_configured_owner() {
    use cma_sandbox_ops::runtime_canary_admission_rules::runtime_canary_owner;
    assert!(runtime_canary_owner(true, &["foreign", "owner"], "owner"));
    assert!(!runtime_canary_owner(false, &["owner"], "owner"));
    assert!(!runtime_canary_owner(true, &["Owner"], "owner"));
    assert!(!runtime_canary_owner(true, &[], "owner"));
}

#[test]
fn canary_catalog_selects_the_first_exact_release_key() {
    use cma_sandbox_ops::runtime_canary_admission_rules::runtime_canary_release_index;
    assert_eq!(
        runtime_canary_release_index(&["other", "release", "release"], "release"),
        Some(1)
    );
    assert_eq!(runtime_canary_release_index(&["Release"], "release"), None);
    assert_eq!(runtime_canary_release_index(&[], "release"), None);
}

#[test]
fn canary_catalog_refuses_release_without_original_scope() {
    use cma_sandbox_ops::runtime_canary_admission_rules::runtime_canary_release;
    let keys = ["earlier", "requested", "requested"];
    assert_eq!(
        runtime_canary_release(true, &["other", "owner"], "owner", &keys, "requested"),
        Some(1)
    );
    assert_eq!(
        runtime_canary_release(true, &["other", "owner"], "outsider", &keys, "requested"),
        None
    );
    assert_eq!(
        runtime_canary_release(false, &["owner"], "owner", &keys, "requested"),
        None
    );
    assert_eq!(
        runtime_canary_release(true, &["owner"], "owner", &keys, "missing"),
        None
    );
}

#[tokio::test]
async fn canary_redemption_probes_only_the_original_desktop_release() {
    use cma_sandbox_ops::runtime_canary_admission::fresh_runtime_canary;
    use cma_sandbox_ops::runtime_canary_admission_rules::{
        RuntimeCanaryDesktop as Desktop, RuntimeCanaryLane as Lane,
    };
    use std::cell::Cell;
    use std::future::ready;

    for (lane, observation, expected, probe) in [
        (Lane::Agent, None, true, false),
        (Lane::DebianDesktop, None, false, true),
        (Lane::DebianDesktop, Some(Desktop::Available), true, true),
        (Lane::DebianDesktop, Some(Desktop::Unsupported), false, true),
        (
            Lane::DebianDesktop,
            Some(Desktop::TemporarilyUnavailable),
            false,
            true,
        ),
    ] {
        let release = (lane, "release", "image", 2000, 4096);
        let called = Cell::new(false);
        let selected = fresh_runtime_canary(
            Some(&release),
            |release| release.0,
            |row| {
                assert!(std::ptr::eq(row, &release));
                assert_eq!(row.2, "image");
                assert_eq!((row.3, row.4), (2000, 4096));
                assert!(!called.replace(true));
                ready(observation)
            },
        )
        .await;
        assert_eq!(selected, expected.then_some(&release));
        assert_eq!(called.get(), probe);
    }

    let absent = fresh_runtime_canary(
        None::<&()>,
        |_| panic!("an absent release has no lane"),
        |_| -> std::future::Ready<Option<Desktop>> {
            panic!("an absent release must not be probed")
        },
    )
    .await;
    assert_eq!(absent, None);
}

#[tokio::test]
async fn canary_redemption_reads_then_validates_then_writes() {
    use cma_sandbox_ops::runtime_canary_admission::redeem_runtime_canary;
    use std::cell::RefCell;
    use std::future::ready;

    for (closed, fresh, valid, written, expected, order) in [
        (
            true,
            Some("fresh"),
            true,
            Ok("receipt"),
            Err("closed"),
            &[][..],
        ),
        (
            false,
            Some("fresh"),
            false,
            Ok("receipt"),
            Err("invalid"),
            &["observe", "prepare"][..],
        ),
        (
            false,
            Some("fresh"),
            true,
            Ok("receipt"),
            Ok("receipt"),
            &["observe", "prepare", "write"][..],
        ),
        (
            false,
            None,
            true,
            Ok("replayed"),
            Ok("replayed"),
            &["observe", "prepare", "write"][..],
        ),
        (
            false,
            Some("fresh"),
            true,
            Err("unresolved"),
            Err("unresolved"),
            &["observe", "prepare", "write"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let request = ("exact owner and grant", "operation key", "release key", 5);
        let result = redeem_runtime_canary(
            closed,
            request,
            || "closed",
            async |observed: &(&str, &str, &str, i32)| {
                assert_eq!(*observed, request);
                calls.borrow_mut().push("observe");
                fresh
            },
            |received, selected| {
                assert_eq!(received, request);
                assert_eq!(selected, fresh);
                calls.borrow_mut().push("prepare");
                if valid {
                    Ok((received, selected))
                } else {
                    Err("invalid")
                }
            },
            |prepared| {
                assert_eq!(prepared, (request, fresh));
                calls.borrow_mut().push("write");
                ready(written)
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(calls.into_inner(), order);
    }
}

#[tokio::test]
async fn canary_configure_preserves_closed_before_write() {
    use cma_sandbox_ops::runtime_canary_admission::configure_runtime_canary;
    use std::cell::Cell;
    use std::future::ready;

    for (open, enabled, written, expected, call) in [
        (true, false, Ok(5), Ok(None), None),
        (false, false, Ok(5), Ok(Some(5)), Some(false)),
        (true, true, Ok(7), Ok(Some(7)), Some(true)),
        (false, true, Err("store"), Err("store"), Some(false)),
    ] {
        let observed = Cell::new(None);
        let actual = configure_runtime_canary(open, enabled, |open| {
            assert_eq!(observed.replace(Some(open)), None);
            ready(written)
        })
        .await;
        assert_eq!(actual, expected);
        assert_eq!(observed.get(), call);
    }
}

#[tokio::test]
async fn canary_grant_reads_then_prepares_then_writes() {
    use cma_sandbox_ops::runtime_canary_admission::grant_runtime_canary;
    use std::cell::RefCell;
    use std::future::ready;

    for (fresh, valid, written, expected, order) in [
        (
            Some("exact release"),
            false,
            Ok("grant"),
            Err("invalid"),
            &["fresh", "prepare"][..],
        ),
        (
            Some("exact release"),
            true,
            Ok("grant"),
            Ok("grant"),
            &["fresh", "prepare", "write"][..],
        ),
        (
            None,
            true,
            Ok("replayed"),
            Ok("replayed"),
            &["fresh", "prepare", "write"][..],
        ),
    ] {
        let request = ("owner", "release", 7, "original expiry");
        let calls = RefCell::new(Vec::new());
        let result = grant_runtime_canary(
            request,
            |observed| {
                assert_eq!(*observed, request);
                calls.borrow_mut().push("fresh");
                fresh
            },
            |received, selected| {
                assert_eq!(received, request);
                assert_eq!(selected, fresh);
                calls.borrow_mut().push("prepare");
                if valid {
                    Ok((received, selected))
                } else {
                    Err("invalid")
                }
            },
            |prepared| {
                assert_eq!(prepared, (request, fresh));
                calls.borrow_mut().push("write");
                ready(written)
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(calls.into_inner(), order);
    }
}
