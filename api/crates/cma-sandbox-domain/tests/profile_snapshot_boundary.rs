use serde_json::json;

fn sandbox_content() -> cma_sandbox_domain::profiles::SandboxProfileContent {
    serde_json::from_value(json!({
        "cpu_millis": 100,
        "memory_mib": 128,
        "agent_provider": "codex",
        "model_access": "chronoai_managed",
        "max_workspaces": 1,
        "max_agents_per_workspace": 1,
    }))
    .unwrap()
}

#[test]
fn profile_commands_preserve_byte_and_heredoc_boundaries() {
    use cma_sandbox_domain::profiles::{validate_command, ProfileError};

    for command in [
        "é".repeat(2048),
        "cat <<'END' > data\r\nbody\r\nEND\r\n".into(),
        "cat <<-\u{2003}\"END\"\n\tbody\n\tEND".into(),
        "cat <<\u{2003}END\nbody\nEND".into(),
        "cat <<A\u{000b}B\tignored\nA\u{000b}B".into(),
        "cat <<END\u{000c}ignored\nEND".into(),
        "cat <<MISSING\ncat <<LATER\nLATER".into(),
        "cat <<'\n'".into(),
    ] {
        assert_eq!(validate_command(&command), Ok(()), "{command:?}");
    }
    for command in [
        String::new(),
        "é".repeat(2048) + "a",
        "cat <<END\n\0\nEND".into(),
        "echo first\necho second".into(),
        "cat <<END\n\tEND".into(),
        "cat <<END\nEND\r".into(),
        "cat <<-END\n END".into(),
        "cat <<'END\nEND".into(),
        "cat <<''\n\n".into(),
        "END\ncat <<END".into(),
        "cat <<FIRST <<SECOND\nSECOND".into(),
        "cat <<A\u{000b}B\tignored\nA".into(),
        "cat <<END\u{2003}ignored\nEND".into(),
    ] {
        assert_eq!(
            validate_command(&command),
            Err(ProfileError::new("invalid_command", "commands")),
            "{command:?}"
        );
    }
}

#[test]
fn profile_heredoc_lines_match_rust_lines() {
    use cma_sandbox_domain::profiles::heredoc::next_heredoc_line;

    let alphabet = ['\r', '\n', 'Q', 'é'];
    for length in 0..=5 {
        for mut index in 0..alphabet.len().pow(length) {
            let mut text = String::new();
            for _ in 0..length {
                text.push(alphabet[index % alphabet.len()]);
                index /= alphabet.len();
            }
            let mut rest = text.as_bytes();
            for expected in text.lines() {
                assert!(!rest.is_empty(), "{text:?}");
                let (line, next) = next_heredoc_line(rest);
                assert_eq!(line, expected.as_bytes(), "{text:?}");
                assert!(next.len() < rest.len(), "{text:?}");
                rest = next;
            }
            assert!(rest.is_empty(), "{text:?}");
        }
    }
}

#[test]
fn profile_heredoc_whitespace_matches_unicode() {
    use cma_sandbox_domain::profiles::heredoc::{heredoc_space_end, heredoc_space_width};

    for scalar in (0..=char::MAX as u32).filter_map(char::from_u32) {
        let mut buffer = [0; 4];
        let encoded = scalar.encode_utf8(&mut buffer);
        let expected = if scalar.is_whitespace() { encoded.len() } else { 0 };
        assert_eq!(heredoc_space_width(encoded.as_bytes()), expected, "{scalar:?}");
    }
    for text in ["", "\t\u{0085}\u{200a}END", "\u{3000}\u{1680}", "\u{200b}\tEND"] {
        assert_eq!(heredoc_space_end(text.as_bytes()), text.len() - text.trim_start().len());
    }
}

#[test]
fn workspace_name_requires_an_ascii_letter_or_digit_first() {
    use cma_sandbox_domain::profiles::validate_workspace_name;
    assert_eq!(validate_workspace_name("7.repo-a_b"), Ok(()));
    assert_eq!(validate_workspace_name(&"a".repeat(64)), Ok(()));
    for invalid in ["", "_a", ".a", "-a", "a/b", "é", &"a".repeat(65)] {
        assert_eq!(
            validate_workspace_name(invalid).unwrap_err().to_string(),
            "invalid_workspace_name: name"
        );
    }
}

#[test]
fn workspace_profile_name_prefers_explicit_and_strips_git_suffix() {
    use cma_sandbox_domain::profiles::{ProfileError, WorkspaceLocation, WorkspaceProfileContent};

    let mut content = WorkspaceProfileContent {
        location: WorkspaceLocation::GitRepository {
            url: "not a URL".into(),
            reference: None,
        },
        name: "explicit.git".into(),
        setup_commands: Vec::new(),
        agent_profiles: Vec::new(),
    };
    assert_eq!(content.workspace_name(), Ok("explicit.git".into()));
    content.name = "-invalid".into();
    assert_eq!(
        content.workspace_name(),
        Err(ProfileError::new("invalid_workspace_name", "name"))
    );
    content.name.clear();
    for (url, expected) in [
        ("https://example.invalid/team/name.git/", Ok("name".into())),
        ("https://example.invalid/team/name.git///", Ok("name".into())),
        ("https://example.invalid/team/name.git.git/?ignored", Ok("name.git".into())),
        ("https://example.invalid/team/name.GIT", Ok("name.GIT".into())),
        ("https://example.invalid/", Err(ProfileError::new("invalid_repository", "location.url"))),
        ("https://example.invalid///", Err(ProfileError::new("invalid_repository", "location.url"))),
        ("data:text/plain,team/name.git", Err(ProfileError::new("invalid_repository", "location.url"))),
        ("https://example.invalid/team/.git", Err(ProfileError::new("invalid_workspace_name", "name"))),
        ("not a URL", Err(ProfileError::new("invalid_repository", "location.url"))),
    ] {
        content.location = WorkspaceLocation::GitRepository { url: url.into(), reference: None };
        assert_eq!(content.workspace_name(), expected, "{url}");
    }
    content.location = WorkspaceLocation::Directory { name: "directory".into() };
    assert_eq!(
        content.workspace_name(),
        Err(ProfileError::new("invalid_workspace_name", "name"))
    );
}

#[test]
fn workspace_profile_reports_first_refusal() {
    use cma_sandbox_domain::profiles::{ProfileError, ProfileRef, WorkspaceLocation, WorkspaceProfileContent};
    use cma_types::AgentProfileId;

    let entry = ProfileRef::new(AgentProfileId("agp_fixture".into()), 0);
    let mut content = WorkspaceProfileContent {
        location: WorkspaceLocation::GitRepository { url: "not a URL".into(), reference: None },
        name: "-invalid".into(),
        setup_commands: vec![String::new(); 17],
        agent_profiles: vec![entry; 9],
    };
    assert_eq!(content.validate(), Err(ProfileError::new("invalid_repository", "location.url")));
    content.location = WorkspaceLocation::Directory { name: "valid".into() };
    assert_eq!(content.validate(), Err(ProfileError::new("invalid_workspace_name", "name")));
    content.name = "valid".into();
    assert_eq!(content.validate(), Err(ProfileError::new("too_many_commands", "commands")));
    content.setup_commands = vec!["cat <<EOF\nmissing terminator".into()];
    assert_eq!(content.validate(), Err(ProfileError::new("invalid_command", "commands")));
    let marker = "# cma:after-credentials\n";
    content.setup_commands = vec![format!("{marker}{}", "a".repeat(4097 - marker.len()))];
    assert_eq!(content.validate(), Err(ProfileError::new("invalid_command", "commands")));
    content.setup_commands[0].pop();
    assert_eq!(content.validate(), Err(ProfileError::new("too_many_agent_profiles", "agent_profiles")));
    content.agent_profiles.truncate(2);
    assert_eq!(content.validate(), Err(ProfileError::new("invalid_agent_profile_reference", "agent_profiles")));
    content.agent_profiles[0].revision = 1;
    content.agent_profiles[1].revision = 1;
    assert_eq!(content.validate(), Err(ProfileError::new("invalid_agent_profile_reference", "agent_profiles")));
    content.agent_profiles[1].revision = 2;
    assert_eq!(content.validate(), Ok(()));
}

#[test]
fn profile_command_count_precedes_command_refusal() {
    use cma_sandbox_domain::profiles::{ProfileCapacityBounds, ProfileError};

    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 8000,
        min_memory_mib: 128,
        max_memory_mib: 16_384,
    };
    let mut content = sandbox_content();
    content.software_install_commands = vec!["echo ok".into(); 32];
    assert_eq!(content.validate(bounds), Ok(()));
    content.software_install_commands[31].clear();
    assert_eq!(
        content.validate(bounds),
        Err(ProfileError::new("invalid_command", "commands")),
    );
    content.software_install_commands.push("echo ok".into());
    assert_eq!(
        content.validate(bounds),
        Err(ProfileError::new("too_many_commands", "commands")),
    );
}

#[test]
fn existing_grants_preserve_the_legacy_model_connection_until_replaced() {
    use cma_sandbox_domain::profiles::ModelAccess;
    use cma_types::ServiceId;
    let mut content = sandbox_content();
    content.service_scopes = vec![ServiceId::new("ornn-api")];
    let legacy = [ServiceId::new("chrono-llm"), ServiceId::new("ornn-api")];
    assert_eq!(
        content.connection_services_for_grants(&legacy),
        [ServiceId::new("ornn-api"), ServiceId::new("chrono-llm")]
    );
    let both = [
        ServiceId::new("chrono-llm"),
        ServiceId::new("chrono-llm-public"),
        ServiceId::new("ornn-api"),
    ];
    assert_eq!(
        content.connection_services_for_grants(&both),
        [
            ServiceId::new("ornn-api"),
            ServiceId::new("chrono-llm-public")
        ]
    );
    content.model_access = ModelAccess::OwnCredentials;
    assert_eq!(
        content.connection_services_for_grants(&legacy),
        [
            ServiceId::new("ornn-api"),
            ServiceId::new("cma:codex-subscription")
        ]
    );
}

#[test]
fn agent_content_reports_the_first_invalid_field() {
    use cma_sandbox_domain::profiles::{
        AgentProfileContent, PermissionLevel, SkillRef, SkillSource, ThinkingEffort,
    };
    use cma_types::SkillId;
    let mut content = AgentProfileContent {
        isolated_agent: false,
        model: Some(" ".into()),
        thinking_effort: ThinkingEffort::High,
        permission_level: PermissionLevel::Guarded,
        skills: vec![
            SkillRef {
                source: SkillSource::Ornn,
                id: SkillId::new(""),
                version: None
            };
            33
        ],
        system_prompt: "x".repeat(32_769),
    };
    let refusal = |content: &AgentProfileContent| content.validate().unwrap_err().to_string();
    assert_eq!(refusal(&content), "invalid_model: model");
    content.model = None;
    assert_eq!(refusal(&content), "too_many_skills: skills");
    content.skills.pop();
    assert_eq!(refusal(&content), "system_prompt_too_long: system_prompt");
    content.system_prompt.pop();
    assert_eq!(refusal(&content), "invalid_skill: skills");
    for skill in &mut content.skills {
        skill.id = SkillId::new("research");
    }
    assert_eq!(content.validate(), Ok(()));
}

#[test]
fn runtime_image_uses_a_repository_and_a_lowercase_sha256_digest() {
    use cma_sandbox_domain::profiles::valid_runtime_image;

    let digest = "0123456789abcdef".repeat(4);
    let long_name = "a".repeat(2048);
    for name in ["x", "Registry.example:5000/a-b_v1", &long_name] {
        assert!(valid_runtime_image(&format!("{name}@sha256:{digest}")));
    }
    for name in [
        "",
        "/repo",
        "repo:",
        "registry//repo",
        "https://registry/repo",
        "registry/repo@tag",
        "registry/répo",
        &"a".repeat(2049),
    ] {
        assert!(
            !valid_runtime_image(&format!("{name}@sha256:{digest}")),
            "{name}"
        );
    }
    for reference in [
        format!("repo@sha256:{}", digest.to_uppercase()),
        format!("repo@sha256:{}g", &digest[..63]),
        format!("repo@sha256:{}", &digest[..63]),
        format!("repo@sha256:{digest}0"),
        format!("repo@SHA256:{digest}"),
        format!("repo@sha512:{digest}"),
    ] {
        assert!(!valid_runtime_image(&reference), "{reference}");
    }
}

#[test]
fn sandbox_capacity_reports_the_first_invalid_field() {
    use cma_sandbox_domain::profiles::{
        ProfileCapacityBounds, SandboxProfileContent, WorkspaceProfileRef,
    };
    use cma_types::WorkspaceProfileId;
    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 8000,
        min_memory_mib: 128,
        max_memory_mib: 16_384,
    };
    let mut content = sandbox_content();
    content.cpu_millis = 99;
    content.memory_mib = 16_385;
    content.runtime_image = Some("latest".into());
    content.max_workspaces = 0;
    content.max_agents_per_workspace = 17;
    content.workspace_profiles = vec![WorkspaceProfileRef::new(
        WorkspaceProfileId("wkp_fixture".into()),
        0,
    )];
    let refusal =
        |content: &SandboxProfileContent| content.validate(bounds).unwrap_err().to_string();
    assert_eq!(refusal(&content), "cpu_out_of_bounds: cpu_millis");
    content.cpu_millis = 100;
    assert_eq!(refusal(&content), "memory_out_of_bounds: memory_mib");
    content.memory_mib = 16_384;
    assert_eq!(refusal(&content), "invalid_runtime_image: runtime_image");
    content.runtime_image = None;
    assert_eq!(refusal(&content), "invalid_workspace_limit: max_workspaces");
    content.max_workspaces = 1;
    assert_eq!(
        refusal(&content),
        "invalid_agent_limit: max_agents_per_workspace"
    );
    content.max_agents_per_workspace = 16;
    assert_eq!(
        refusal(&content),
        "invalid_workspace_profile_reference: workspace_profiles"
    );
    content.workspace_profiles[0].revision = 1;
    assert_eq!(content.validate(bounds), Ok(()));
}

#[test]
fn profile_integration_filters_provider_without_reordering() {
    use cma_types::ServiceId;

    let mut content = sandbox_content();
    let provider = content.agent_provider.connection_services();
    content.service_scopes = [
        "second",
        provider.managed,
        "first",
        provider.subscription,
        "second",
        provider.legacy_managed,
    ]
    .into_iter()
    .map(ServiceId::new)
    .collect();
    assert_eq!(
        content.integration_connection_services(),
        ["second", "first", "second"].map(ServiceId::new)
    );
}

#[test]
fn profile_connections_append_the_exact_provider() {
    use cma_sandbox_domain::profiles::ModelAccess;
    use cma_types::ServiceId;

    let mut content = sandbox_content();
    let provider = content.agent_provider.connection_services();
    content.service_scopes = ["second", provider.managed, "first", "second"]
        .into_iter()
        .map(ServiceId::new)
        .collect();
    assert_eq!(
        content.connection_services(),
        ["second", "first", "second", provider.managed].map(ServiceId::new)
    );
    content.model_access = ModelAccess::OwnCredentials;
    assert_eq!(
        content.connection_services(),
        ["second", "first", "second", provider.subscription].map(ServiceId::new)
    );
}

#[test]
fn profile_visibility_preserves_literal_tags() {
    use cma_sandbox_domain::profiles::ProfileVisibility;

    for (visibility, tag) in [
        (ProfileVisibility::Private, "private"),
        (ProfileVisibility::Public, "public"),
    ] {
        assert_eq!(visibility.as_str(), tag);
        assert_eq!(serde_json::to_value(visibility).unwrap(), json!(tag));
        assert_eq!(
            serde_json::from_value::<ProfileVisibility>(json!(tag)).unwrap(),
            visibility
        );
    }
    assert!(serde_json::from_value::<ProfileVisibility>(json!("Public")).is_err());
}

#[test]
fn profile_grants_keep_scope_order_and_required_routes() {
    use cma_sandbox_domain::profiles::ModelAccess;
    use cma_types::ServiceId;

    let mut content = sandbox_content();
    let provider = content.agent_provider.connection_services();
    content.service_scopes = ["beta", provider.legacy_managed, "alpha", "beta", "unused"]
        .into_iter()
        .map(ServiceId::new)
        .collect();
    let legacy = [
        "extra",
        provider.subscription,
        "beta",
        "extra",
        "alpha",
        provider.legacy_managed,
    ]
    .map(ServiceId::new);
    assert_eq!(
        content.connection_services_for_grants(&legacy),
        ["beta", "alpha", "beta", "extra", provider.legacy_managed].map(ServiceId::new)
    );
    let mut both = legacy.to_vec();
    both.push(ServiceId::new(provider.managed));
    assert_eq!(
        content.connection_services_for_grants(&both),
        ["beta", "alpha", "beta", "extra", provider.managed].map(ServiceId::new)
    );
    content.model_access = ModelAccess::OwnCredentials;
    assert_eq!(
        content.connection_services_for_grants(&both),
        ["beta", "alpha", "beta", "extra", provider.subscription].map(ServiceId::new)
    );
}

#[test]
fn profile_credentials_keep_only_authorized_sorted_services() {
    use cma_sandbox_domain::profiles::ModelAccess;
    use cma_types::ServiceId;

    let mut content = sandbox_content();
    let provider = content.agent_provider.connection_services();
    content.service_scopes = ["beta", provider.legacy_managed, "beta", "alpha"]
        .into_iter()
        .map(ServiceId::new)
        .collect();
    let baseline =
        ["beta", "aardvark", provider.managed, provider.subscription].map(ServiceId::new);
    assert_eq!(
        content.credential_services(&baseline),
        ["aardvark", "alpha", "beta", provider.managed].map(ServiceId::new)
    );
    content.model_access = ModelAccess::OwnCredentials;
    assert_eq!(
        content.credential_services(&baseline),
        ["aardvark", "alpha", "beta"].map(ServiceId::new)
    );
}

#[test]
fn sandbox_profile_uses_original_reference_and_environment_rules() {
    use cma_sandbox_domain::profiles::{
        EnvironmentVariable, ProfileCapacityBounds, WorkspaceProfileRef,
    };
    use cma_types::WorkspaceProfileId;

    let mut content = sandbox_content();
    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 200,
        min_memory_mib: 128,
        max_memory_mib: 256,
    };
    content.workspace_profiles = vec![WorkspaceProfileRef::new(
        WorkspaceProfileId("workspace".into()),
        0,
    )];
    assert_eq!(
        content.validate(bounds).unwrap_err().code,
        "invalid_workspace_profile_reference"
    );
    content.workspace_profiles[0].revision = 1;
    content.environment_variables = (0..65)
        .map(|i| EnvironmentVariable {
            name: format!("VALUE_{i}"),
            value: "value".into(),
        })
        .collect();
    assert_eq!(
        content.validate(bounds).unwrap_err().code,
        "too_many_environment_variables"
    );
    content.environment_variables.pop();
    assert!(content.validate(bounds).is_ok());
    content.environment_variables[1].name = content.environment_variables[0].name.clone();
    assert_eq!(
        content.validate(bounds).unwrap_err().code,
        "duplicate_environment_variable"
    );
    content.environment_variables[1].value = "\0".into();
    assert_eq!(
        content.validate(bounds).unwrap_err().code,
        "invalid_environment_value"
    );
}

#[test]
fn profile_repository_preserves_url_refusal_precedence() {
    use cma_sandbox_domain::profiles::{ProfileError, WorkspaceLocation};

    let check = |url: &str, reference: Option<&str>| {
        WorkspaceLocation::GitRepository {
            url: url.into(),
            reference: reference.map(str::to_owned),
        }
        .validate()
    };
    assert_eq!(check("https://github.com/owner/repo", None), Ok(()));
    let bad_url = Err(ProfileError::new("invalid_repository", "location.url"));
    for url in [
        "not a URL",
        "http://github.com/owner/repo",
        "https://github.com/owner",
        "https://github.com/owner/repo?",
        "https://github.com/owner/repo#",
        "https://user@github.com/owner/repo",
        "https://github.com:444/owner/repo",
    ] {
        assert_eq!(check(url, Some("-invalid")), bad_url, "{url:?}");
    }
    assert_eq!(
        check("https://github.com/owner/repo", Some("-invalid")),
        Err(ProfileError::new(
            "invalid_repository_reference",
            "location.reference"
        ))
    );
}
