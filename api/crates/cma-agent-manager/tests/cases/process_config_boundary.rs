use cma_agent_manager::config::{
    admission_log, bot_father::BotFatherConfig, gateway::GatewayConfig,
};
use cma_agent_manager::config::{staging_sandbox::StagingSandboxControls, suggestion_control};

fn lookup<'a>(
    settings: &'a [(&'a str, &'a str)],
) -> impl FnMut(&str) -> Result<Option<String>, String> + 'a {
    move |key| {
        Ok(settings
            .iter()
            .find(|(setting, _)| *setting == key)
            .map(|(_, value)| (*value).to_owned()))
    }
}

#[test]
fn process_tokens_keep_their_setting_specific_grammar() {
    let ids = admission_log::from_lookup(&mut lookup(&[(
        "CHRONO_AGENT_LOG_ADMISSION_AGENTS",
        "agt_z,agt_A_1",
    )]))
    .unwrap();
    assert_eq!(
        ids.into_iter().map(|id| id.0).collect::<Vec<_>>(),
        ["agt_A_1", "agt_z"],
    );
    let names = (0..17).map(|i| format!("agt_item{i}")).collect::<Vec<_>>();
    for (count, expected) in [(16, true), (17, false)] {
        let raw = names[..count].join(",");
        assert_eq!(
            admission_log::from_lookup(&mut lookup(&[("CHRONO_AGENT_LOG_ADMISSION_AGENTS", &raw)]))
                .is_ok(),
            expected,
        );
    }
    for raw in ["agt_", "agt_a-1", "agt_a,agt_a"] {
        assert!(admission_log::from_lookup(&mut lookup(&[(
            "CHRONO_AGENT_LOG_ADMISSION_AGENTS",
            raw,
        )]))
        .is_err());
    }
    assert_eq!(BotFatherConfig::from_lookup(&mut lookup(&[])), Ok(None));
    assert_eq!(
        BotFatherConfig::from_lookup(&mut lookup(&[("CHRONO_BOT_FATHER_BINDING_ID", "")])),
        Ok(None),
    );
    assert!(BotFatherConfig::from_lookup(&mut lookup(&[
        ("CHRONO_BOT_FATHER_BINDING_ID", "bnd_",)
    ]))
    .is_err());
    let accepted = BotFatherConfig::from_lookup(&mut lookup(&[
        ("CHRONO_BOT_FATHER_BINDING_ID", "bnd_"),
        ("CHRONO_BOT_FATHER_TELEGRAM_USERNAME", "abc_1"),
    ]))
    .unwrap()
    .unwrap();
    assert_eq!(accepted.binding_id, "bnd_");
    assert_eq!(accepted.username, "abc_1");
    assert!(BotFatherConfig::from_lookup(&mut lookup(&[
        ("CHRONO_BOT_FATHER_BINDING_ID", "bnd_"),
        ("CHRONO_BOT_FATHER_TELEGRAM_USERNAME", "abc-1"),
    ]))
    .is_err());
}

#[test]
fn gateway_and_relay_keep_exact_route_policies() {
    assert!(GatewayConfig::from_lookup(&mut lookup(&[]))
        .unwrap()
        .is_none());
    assert!(
        GatewayConfig::from_lookup(&mut lookup(&[("CHRONO_CMAEG_BASE_URL", "")]))
            .unwrap()
            .is_none()
    );
    assert!(GatewayConfig::from_lookup(&mut lookup(&[(
        "CHRONO_CMAEG_BINDING_PREPARATION_ENABLED",
        "true"
    )]))
    .is_err());
    let addresses = [
        ("CHRONO_CMAEG_BASE_URL", "http://localhost:8081"),
        ("CHRONO_CMAEG_PUBLIC_URL", "https://gateway.example"),
        (
            "CHRONO_CMAEG_PUBLIC_API_URL",
            "https://gateway.example/A_1/v-2",
        ),
    ];
    let fallback = [
        addresses[0],
        ("CHRONO_CMAEG_PUBLIC_URL", "https://gateway.example/"),
        ("CHRONO_CMAEG_PUBLIC_API_URL", ""),
    ];
    for settings in [&fallback[..2], &fallback[..]] {
        let config = GatewayConfig::from_lookup(&mut lookup(settings))
            .unwrap()
            .unwrap();
        assert_eq!(config.public_url, "https://gateway.example/");
        assert_eq!(config.public_api_url, "https://gateway.example");
    }
    let mut whitespace = fallback;
    whitespace[2].1 = " ";
    assert!(GatewayConfig::from_lookup(&mut lookup(&whitespace)).is_err());
    assert_eq!(
        GatewayConfig::from_lookup(&mut lookup(&addresses))
            .unwrap()
            .unwrap()
            .public_api_url,
        "https://gateway.example/A_1/v-2"
    );
    for address in [
        "https://gateway.example",
        "http://localhost:8090/event-gateway",
        "http://127.0.0.1:8090/event-gateway",
        "http://[::1]:8090/event-gateway",
    ] {
        let mut configured = addresses;
        configured[2].1 = address;
        assert_eq!(
            GatewayConfig::from_lookup(&mut lookup(&configured))
                .unwrap()
                .unwrap()
                .public_api_url,
            address,
        );
    }
    let root = "https://gateway.example/";
    let at_limit = format!("{root}{}", "a".repeat(2_048 - root.len()));
    let above_limit = format!("{at_limit}a");
    let mut configured = addresses;
    configured[2].1 = &at_limit;
    assert_eq!(
        GatewayConfig::from_lookup(&mut lookup(&configured))
            .unwrap()
            .unwrap()
            .public_api_url,
        at_limit,
    );
    for path in [
        "https://gateway.example/A//v2",
        "https://gateway.example/A%20B",
        "https://gateway.example/v2/",
        "http://gateway.example/event-gateway",
        "https://user@gateway.example/event-gateway",
        "https://gateway.example/event-gateway?token=fixture",
        "https://gateway.example/event-gateway#fixture",
        &above_limit,
    ] {
        let mut configured = addresses;
        configured[2].1 = path;
        assert!(GatewayConfig::from_lookup(&mut lookup(&configured)).is_err());
    }
    let aliases = (0..9)
        .map(|i| format!("https://alias{i}.example/api"))
        .collect::<Vec<_>>();
    let eight_aliases = aliases[..8].join(",");
    let nine_aliases = aliases.join(",");
    fn settings(value: &str) -> [(&str, &str); 3] {
        [
            ("CHRONO_CMAEG_BASE_URL", "http://localhost:8081"),
            ("CHRONO_CMAEG_PUBLIC_URL", "https://gateway.example"),
            ("CHRONO_CMAEG_PUBLIC_API_ALIASES", value),
        ]
    }
    let config = GatewayConfig::from_lookup(&mut lookup(&settings(&eight_aliases)))
        .unwrap()
        .unwrap();
    assert_eq!(config.public_api_aliases, aliases[..8]);
    assert_eq!(
        GatewayConfig::from_lookup(&mut lookup(&settings(&nine_aliases))).unwrap_err(),
        "CHRONO_CMAEG_PUBLIC_API_ALIASES allows at most eight exact bases",
    );

    use cma_agent_manager::config::provider_tool_relay;
    let origin = "https://gateway.example";
    let source = "https://old.example/mcp";
    let upstream = "https://gateway.example/event-gateway/mcp";
    let first = "bnd_0123456789abcdef0123456789abcdef";
    let second = "bnd_1123456789abcdef0123456789abcdef";
    for (source, upstream, bindings, accepted) in [
        (source, upstream, [second, first, second], true),
        ("http://old.example/mcp", upstream, [first; 3], false),
        (source, "https://other.example/event-gateway/mcp", [first; 3], false),
        (source, upstream, [first, "bnd_bad", second], false),
    ] {
        let value = serde_json::json!({
            "bindings": bindings,
            "from_endpoint": source,
            "upstream": upstream,
        }).to_string();
        let result = provider_tool_relay::parse(
            &mut lookup(&[("CHRONO_PROVIDER_TOOL_RELAY", &value)]),
            origin,
        );
        if accepted {
            let accepted = result.unwrap().unwrap();
            assert_eq!(accepted.from_endpoint, source);
            assert_eq!(accepted.upstream, upstream);
            assert_eq!(accepted.bindings, [first, second]);
        } else {
            assert_eq!(
                result.unwrap_err(),
                "CHRONO_PROVIDER_TOOL_RELAY requires exact binding IDs and one canonical gateway migration",
            );
        }
    }

    let relay = cma_agent_manager::config::provider_tool_relay::ProviderToolRelay {
        bindings: vec!["bnd_one".into()],
        from_endpoint: "https://old.example/mcp".into(),
        upstream: "https://gateway.example/event-gateway/mcp".into(),
    };
    assert!(relay.applies("bnd_one", "https://old.example/mcp"));
    assert!(!relay.applies("bnd_one", "https://old.example/mcp/"));
    assert!(!relay.applies("bnd_other", "https://old.example/mcp"));
}

#[test]
fn staging_settings_keep_the_exact_environment_and_id_order() {
    let sandbox = "sbx_00000000000000000000000000000001";
    let agent = "agt_00000000000000000000000000000002";
    let pair = format!("{sandbox},{agent}");
    fn settings<'a>(
        environment: &'a str,
        sandbox: &'a str,
        pair: &'a str,
    ) -> [(&'static str, &'a str); 3] {
        [
            ("CHRONO_ENVIRONMENT", environment),
            ("CHRONO_STAGING_DROP_ACP_OPEN_REPLY_FOR_SANDBOX", sandbox),
            ("CHRONO_STAGING_SUGGESTION_CONTROL", pair),
        ]
    }
    let staged = settings("staging", sandbox, &pair);
    let controls = StagingSandboxControls::from_lookup(&mut lookup(&staged)).unwrap();
    assert_eq!(controls.open_reply_loss.as_deref(), Some(sandbox));
    assert!(controls.park_runtime_update.is_none());
    assert!(controls.log_recovery_refusal.is_none());
    let target = suggestion_control::from_lookup(&mut lookup(&staged))
        .unwrap()
        .unwrap();
    assert_eq!(target.sandbox_id, sandbox);
    assert_eq!(target.agent_id, agent);
    let other = settings("Staging", sandbox, &pair);
    assert!(StagingSandboxControls::from_lookup(&mut lookup(&other))
        .unwrap()
        .open_reply_loss
        .is_none(),);
    assert!(suggestion_control::from_lookup(&mut lookup(&other))
        .unwrap()
        .is_none());
    assert!(suggestion_control::from_lookup(&mut lookup(&[
        ("CHRONO_ENVIRONMENT", "staging"),
        (
            "CHRONO_STAGING_SUGGESTION_CONTROL",
            "agt_00000000000000000000000000000002,sbx_00000000000000000000000000000001"
        ),
    ]))
    .is_err());
}

#[test]
fn connection_age_uses_the_old_canonical_decimal_bounds() {
    use cma_agent_manager::config::http_connections::max_age;
    use std::time::Duration;

    let key = "CHRONO_HTTP_CONNECTION_MAX_AGE_SECONDS";
    assert_eq!(max_age(&mut lookup(&[])).unwrap(), None);
    for (raw, expected) in [("30", 30), ("86400", 86_400)] {
        assert_eq!(
            max_age(&mut lookup(&[(key, raw)])).unwrap(),
            Some(Duration::from_secs(expected))
        );
    }
    for raw in ["29", "86401", "030", "+30", "30 "] {
        assert!(max_age(&mut lookup(&[(key, raw)])).is_err());
    }
}

#[test]
fn repository_bundle_defers_to_the_exact_standalone_key() {
    use cma_agent_manager::config::repository_runtime_images::with_bundle;

    let settings = [
        (
            "CHRONO_REPOSITORY_RUNTIME_IMAGES",
            r#"{"public":"from-bundle","managed":"managed-bundle"}"#,
        ),
        ("CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES", ""),
    ];
    let mut load = with_bundle(lookup(&settings)).unwrap();
    assert_eq!(
        load("CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES").unwrap(),
        Some(String::new())
    );
    assert_eq!(
        load("CHRONO_GITHUB_REPOSITORY_RUNTIME_IMAGES")
            .unwrap()
            .as_deref(),
        Some("managed-bundle")
    );
    assert!(load("CHRONO_UNKNOWN").unwrap().is_none());
    let positional = [(
        "CHRONO_REPOSITORY_RUNTIME_IMAGES",
        r#"["public","managed"]"#,
    )];
    assert!(with_bundle(lookup(&positional)).is_err());
}

#[test]
fn endpoint_settings_require_their_existing_destinations() {
    use cma_agent_manager::config::oauth_resource::parse;
    for allowed in [
        "https://gateway.example/scope",
        "http://localhost:8000/scope",
        "http://127.0.0.1/scope",
    ] {
        assert_eq!(
            parse(Some(allowed.to_owned())),
            Ok(Some(allowed.to_owned()))
        );
    }
    for refused in [
        "http://gateway.example/scope",
        "http://[::1]/scope",
        "https://user@gateway.example/scope",
        "https://gateway.example/scope?x=y",
        "https://gateway.example/scope#fragment",
    ] {
        assert_eq!(
            parse(Some(refused.to_owned())),
            Err("Invalid OAuth API resource URL")
        );
    }
}

#[test]
fn rate_limits_keep_defaults_bounds_and_refusal_order() {
    use cma_agent_manager::config::RateLimitConfig;

    let defaults = RateLimitConfig::from_lookup(&mut lookup(&[])).unwrap();
    assert_eq!(defaults.admission_per_minute.get(), 6000);
    assert_eq!(defaults.health_per_minute.get(), 120);
    assert_eq!(defaults.default_per_minute.get(), 600);
    assert_eq!(defaults.create_per_minute.get(), 10);
    assert_eq!(defaults.input_per_minute.get(), 120);
    assert_eq!(defaults.control_per_minute.get(), 120);
    assert!(!defaults.default_lease_enabled);
    assert!(!defaults.anonymous_public.enabled);
    assert_eq!(defaults.anonymous_public.per_minute.get(), 1200);
    assert_eq!(defaults.anonymous_public.concurrency.get(), 16);

    let health = "CHRONO_SERVER_RATE_HEALTH_PER_MINUTE";
    let minimum = RateLimitConfig::from_lookup(&mut lookup(&[(health, "30")])).unwrap();
    assert_eq!(minimum.health_per_minute.get(), 30);
    assert_eq!(
        RateLimitConfig::from_lookup(&mut lookup(&[(health, "29")])).unwrap_err(),
        "CHRONO_SERVER_RATE_HEALTH_PER_MINUTE must be between 30 and 4294967295",
    );
    let invalid = [
        ("CHRONO_SERVER_RATE_DEFAULT_LEASE_ENABLED", "TRUE"),
        ("CHRONO_SERVER_RATE_ANONYMOUS_PUBLIC_ENABLED", "1"),
        (health, "29"),
    ];
    assert_eq!(
        RateLimitConfig::from_lookup(&mut lookup(&invalid)).unwrap_err(),
        "CHRONO_SERVER_RATE_DEFAULT_LEASE_ENABLED must be true or false",
    );
}

#[test]
fn schema_enforcement_is_strict_and_defaults_to_observation() {
    use cma_agent_manager::config::startup_schema::{StartupSchemaMode, KEY};

    for (raw, expected, label) in [
        (None, StartupSchemaMode::Observe, "observe"),
        (Some("false"), StartupSchemaMode::Observe, "observe"),
        (Some("true"), StartupSchemaMode::Enforce, "enforce"),
    ] {
        let mut observed = Vec::new();
        let mode = StartupSchemaMode::from_lookup(&mut |key| {
            observed.push(key.to_owned());
            Ok(raw.map(str::to_owned))
        })
        .unwrap();
        assert_eq!(observed, [KEY]);
        assert_eq!(mode, expected);
        assert_eq!(mode.label(), label);
    }
    assert_eq!(
        StartupSchemaMode::from_lookup(&mut lookup(&[(KEY, "TRUE")])),
        Err("CHRONO_AM_STARTUP_SCHEMA_ENFORCEMENT_ENABLED must be true or false".to_owned()),
    );
}

#[test]
fn public_owner_limit_validates_before_it_applies() {
    use cma_agent_manager::config::public_owner_sandbox_limit::from_lookup;

    let enabled = "CHRONO_PUBLIC_OWNER_SANDBOX_LIMIT_ENABLED";
    let limit = "CHRONO_PUBLIC_OWNER_SANDBOX_LIMIT";
    assert_eq!(from_lookup(&mut lookup(&[])), Ok(None));
    assert_eq!(
        from_lookup(&mut lookup(&[(enabled, "true")]))
            .unwrap()
            .unwrap()
            .get(),
        2,
    );
    assert_eq!(
        from_lookup(&mut lookup(&[(enabled, "true"), (limit, "0007")]))
            .unwrap()
            .unwrap()
            .get(),
        7,
    );
    assert_eq!(
        from_lookup(&mut lookup(&[(enabled, "false"), (limit, "7")])),
        Ok(None),
    );
    for invalid in ["", "0", "+1", "65536"] {
        assert_eq!(
            from_lookup(&mut lookup(&[(enabled, "false"), (limit, invalid)])),
            Err(format!("{limit} must be an integer from 1 to 65535")),
        );
    }
}

#[test]
fn billing_configuration_preserves_credential_modes_and_paths() {
    use cma_agent_manager::config::{
        sandbox_billing::SandboxBillingConfig, usage_billing::UsageBillingConfig,
    };

    let mut funding = vec![
        ("CHRONO_NYXID_SANDBOX_BILLING_ENABLED", "true"),
        (
            "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL",
            "https://funding.example",
        ),
        ("CHRONO_NYXID_SANDBOX_BILLING_CREDENTIAL_REF", "LEGACY_REF"),
        (
            "CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID",
            "01234567-89ab-4cde-8f01-23456789abcd",
        ),
        ("CHRONO_NYXID_SANDBOX_BILLING_CLIENT_ID_REF", ""),
    ];
    let legacy = SandboxBillingConfig::from_lookup(&mut lookup(&funding))
        .unwrap()
        .unwrap();
    assert_eq!(legacy.credential_ref, "LEGACY_REF");
    assert!(legacy.client_credentials.is_none());
    funding[4].1 = "ID_REF";
    assert_eq!(
        SandboxBillingConfig::from_lookup(&mut lookup(&funding)).unwrap_err(),
        "CHRONO_NYXID_SANDBOX_BILLING_CLIENT_ID_REF and CHRONO_NYXID_SANDBOX_BILLING_CLIENT_SECRET_REF must both be set",
    );
    funding.extend([
        (
            "CHRONO_NYXID_SANDBOX_BILLING_CLIENT_SECRET_REF",
            "SECRET_REF",
        ),
        ("ID_REF", "fixture-id"),
        ("SECRET_REF", "fixture-secret"),
    ]);
    let paired = SandboxBillingConfig::from_lookup(&mut lookup(&funding))
        .unwrap()
        .unwrap();
    assert_eq!(paired.credential_ref, "");
    assert_eq!(
        paired.client_credentials,
        Some(("ID_REF".into(), "SECRET_REF".into()))
    );
    funding[3].1 = "01234567-89AB-4CDE-8F01-23456789ABCD";
    assert_eq!(
        SandboxBillingConfig::from_lookup(&mut lookup(&funding)).unwrap_err(),
        "CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID is invalid",
    );

    let mut usage = [
        ("CHRONO_USAGE_BILLING_ENABLED", "true"),
        (
            "CHRONO_USAGE_LAGO_API_URL",
            "https://billing.example/team/api/v1",
        ),
        ("CHRONO_USAGE_LAGO_PLAN_CODE", "fixture-plan"),
        ("CHRONO_USAGE_LAGO_API_KEY", "fixture-key"),
    ];
    let mut reads = Vec::new();
    let selected = UsageBillingConfig::from_lookup(&mut |key| {
        reads.push(key.to_owned());
        lookup(&usage)(key)
    })
    .unwrap()
    .unwrap();
    assert_eq!(selected.api_url.path(), "/team/api/v1/");
    assert_eq!(
        reads,
        [
            "CHRONO_USAGE_BILLING_ENABLED",
            "CHRONO_USAGE_LAGO_API_URL",
            "CHRONO_USAGE_LAGO_PLAN_CODE",
            "CHRONO_USAGE_LAGO_API_KEY",
        ],
    );
    for invalid in [
        "http://billing.example/team/api/v1",
        "https://billing.example/team/api/v2",
    ] {
        usage[1].1 = invalid;
        reads.clear();
        let refused = UsageBillingConfig::from_lookup(&mut |key| {
            reads.push(key.to_owned());
            lookup(&usage)(key)
        });
        assert_eq!(
            refused.err().as_deref(),
            Some("CHRONO_USAGE_LAGO_API_URL must be the complete HTTPS API base ending /api/v1"),
        );
        assert_eq!(reads, ["CHRONO_USAGE_BILLING_ENABLED", "CHRONO_USAGE_LAGO_API_URL"]);
    }
}

#[test]
fn audit_subject_keeps_exact_unicode_input() {
    use cma_agent_manager::config::activity::gateway_audit_subject;
    let key = "CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT";
    assert!(gateway_audit_subject(&mut lookup(&[])).unwrap().is_none());
    let exact = "é".repeat(128);
    let accepted = gateway_audit_subject(&mut lookup(&[(key, &exact)]))
        .unwrap()
        .unwrap();
    assert_eq!(accepted.as_str(), exact);
    for invalid in [
        "".to_owned(),
        " service".to_owned(),
        "hello\u{7f}world".to_owned(),
        "é".repeat(129),
    ] {
        assert_eq!(
            gateway_audit_subject(&mut lookup(&[(key, &invalid)])).unwrap_err(),
            "CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT requires one exact service subject",
        );
    }
}
