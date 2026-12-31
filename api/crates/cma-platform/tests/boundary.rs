use cma_platform::activity_storage::{recorded_range_bound, recorded_range_start};
use cma_platform::model_catalogue::{parse, CatalogueModel, InvalidCatalogue};
use cma_platform::platform::{agent_open_limit, PlatformSettings};
use cma_platform::platform_service::SandboxQuotaOverride;
use cma_platform::profile_authoring::skills::{release_key, valid_skill_id};
use cma_platform::profiles::references::reference_is_readable;
use cma_platform::profiles::{ProfileVisibility, SandboxProfileAvailability};
use cma_platform::settings_defaults::InitialSettings;
use cma_platform::settings_storage::{read_settings, update_pipeline};
use cma_types::{
    AgentProfileId, CoreError, SandboxProfileId, StoreError, SubjectId, WorkspaceProfileId,
};
use mongodb::bson::{doc, Bson, DateTime};
use serde_json::json;

#[test]
fn settings_fence_requires_one_match() {
    use cma_platform::rules::settings_fence_matched;

    assert!(!settings_fence_matched(0));
    assert!(settings_fence_matched(1));
    assert!(!settings_fence_matched(2));
    assert!(!settings_fence_matched(u64::MAX));
}

#[test]
fn settings_concurrency_watch_preserves_revision_and_notification() {
    use cma_platform::platform::ConcurrencySettings;
    use cma_platform::platform_service::StoredPlatformSettings;
    use cma_platform::settings_storage::concurrency::SettingsConcurrency;

    let observation = SettingsConcurrency::default();
    let mut receiver = observation.subscribe();
    assert_eq!(*receiver.borrow(), (0, ConcurrencySettings::default()));
    let mut stored = StoredPlatformSettings {
        revision: 1,
        settings: PlatformSettings::default(),
        changes: Default::default(),
    };
    observation.observe(&stored);
    assert!(!receiver.has_changed().unwrap());
    assert_eq!(*receiver.borrow(), (1, ConcurrencySettings::default()));

    stored.settings.concurrency.agent_open_concurrency = Some(12);
    observation.observe(&stored);
    assert!(!receiver.has_changed().unwrap());
    assert_eq!(*receiver.borrow(), (1, ConcurrencySettings::default()));

    stored.revision = 2;
    observation.observe(&stored);
    assert!(receiver.has_changed().unwrap());
    assert_eq!(
        *receiver.borrow_and_update(),
        (
            2,
            ConcurrencySettings {
                ordinary_relay_requests: None,
                file_preview_concurrency: None,
                agent_open_concurrency: Some(12),
            }
        )
    );

    stored.revision = 1;
    stored.settings.concurrency.agent_open_concurrency = Some(3);
    observation.observe(&stored);
    assert!(!receiver.has_changed().unwrap());
    assert_eq!(receiver.borrow().0, 2);
    assert_eq!(receiver.borrow().1.agent_open_concurrency, Some(12));

    stored.revision = 3;
    stored.settings.concurrency.agent_open_concurrency = Some(12);
    stored.settings.concurrency.file_preview_concurrency = Some(5);
    observation.observe(&stored);
    assert!(receiver.has_changed().unwrap());
    assert_eq!(
        *receiver.borrow_and_update(),
        (
            3,
            ConcurrencySettings {
                ordinary_relay_requests: None,
                file_preview_concurrency: Some(5),
                agent_open_concurrency: Some(12),
            }
        )
    );

    stored.revision = 4;
    stored.settings.concurrency.ordinary_relay_requests = Some(7);
    observation.observe(&stored);
    assert!(receiver.has_changed().unwrap());
    assert_eq!(
        *receiver.borrow_and_update(),
        (
            4,
            ConcurrencySettings {
                ordinary_relay_requests: Some(7),
                file_preview_concurrency: Some(5),
                agent_open_concurrency: Some(12),
            }
        )
    );
}

#[test]
fn concurrency_settings_preserve_the_strict_bson_shape() {
    use cma_platform::platform::ConcurrencySettings;
    use mongodb::bson::{deserialize_from_document, serialize_to_document};

    let limits = ConcurrencySettings {
        ordinary_relay_requests: Some(7),
        file_preview_concurrency: None,
        agent_open_concurrency: Some(12),
    };
    let document = serialize_to_document(&limits).unwrap();
    assert_eq!(
        document.keys().map(String::as_str).collect::<Vec<_>>(),
        ["ordinary_relay_requests", "file_preview_concurrency"]
    );
    assert_eq!(
        document,
        doc! { "ordinary_relay_requests": 7_i32, "file_preview_concurrency": Bson::Null }
    );
    assert_eq!(
        deserialize_from_document::<ConcurrencySettings>(doc! { "ordinary_relay_requests": 7_i32 })
            .unwrap(),
        ConcurrencySettings {
            ordinary_relay_requests: Some(7),
            file_preview_concurrency: None,
            agent_open_concurrency: None,
        }
    );
    assert!(deserialize_from_document::<ConcurrencySettings>(
        doc! { "agent_open_concurrency": 12_i32 }
    )
    .unwrap_err()
    .to_string()
    .contains("unknown field `agent_open_concurrency`"));
}

#[test]
fn release_keys_use_canonical_decimal_components() {
    assert_eq!(release_key("0.0"), Some((0, 0)));
    assert_eq!(release_key("3.190"), Some((3, 190)));
    assert_eq!(
        release_key("0.999999999999999999"),
        Some((0, 999_999_999_999_999_999))
    );
    for invalid in [
        "0",
        ".0",
        "0.",
        "0.01",
        "01.0",
        "0.0.0",
        "0.０",
        "0.9999999999999999999",
    ] {
        assert_eq!(release_key(invalid), None, "{invalid}");
    }
}

#[test]
fn skill_ids_use_the_catalogue_alphabet() {
    assert!(valid_skill_id("Z4_-a"));
    assert!(valid_skill_id(&"A".repeat(64)));
    assert!(!valid_skill_id(&"A".repeat(65)));
    for invalid in ["", ".", "a/b", "é", "a\n"] {
        assert!(!valid_skill_id(invalid), "{invalid:?}");
    }
}

#[test]
fn concurrency_validates_in_registration_order() {
    let mut settings = PlatformSettings::default();
    settings.concurrency.ordinary_relay_requests = Some(4097);
    settings.concurrency.file_preview_concurrency = Some(0);
    settings.concurrency.agent_open_concurrency = Some(42);
    for (expected, repair) in [
        (
            "concurrency.ordinary_relay_requests must be between 1 and 4096",
            (|s: &mut PlatformSettings| s.concurrency.ordinary_relay_requests = Some(4096))
                as fn(&mut PlatformSettings),
        ),
        (
            "concurrency.file_preview_concurrency must be between 1 and 8",
            |s: &mut PlatformSettings| s.concurrency.file_preview_concurrency = Some(8),
        ),
        (
            "concurrency.agent_open_concurrency must be between 1 and 41",
            |s: &mut PlatformSettings| s.concurrency.agent_open_concurrency = Some(41),
        ),
    ] {
        assert_eq!(
            settings.validate(),
            Err(CoreError::InvalidRequest(expected.into()))
        );
        repair(&mut settings);
    }
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn platform_validation_orders_concurrency_budget_and_grace() {
    let mut settings = PlatformSettings::default();
    settings.concurrency.agent_open_concurrency = Some(0);
    settings.model_budget.enabled = true;
    settings.inactivity.auto_pause_enabled = true;
    settings.inactivity.grace_started_at = Some("not a timestamp".into());
    assert_eq!(
        settings.validate(),
        Err(CoreError::InvalidRequest(
            "concurrency.agent_open_concurrency must be between 1 and 41".into()
        ))
    );
    settings.concurrency.agent_open_concurrency = None;
    assert_eq!(
        settings.validate(),
        Err(CoreError::InvalidRequest(
            "model_budget policy is invalid".into()
        ))
    );
    settings.model_budget.enabled = false;
    assert_eq!(
        settings.validate(),
        Err(CoreError::InvalidRequest(
            "inactivity.grace_started_at must be RFC3339".into()
        ))
    );
    settings.inactivity.grace_started_at = None;
    assert_eq!(settings.validate(), Ok(()));
    settings.inactivity.grace_started_at = Some("2026-01-02T03:04:05Z".into());
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn invalid_settings_report_the_first_exact_refusal() {
    let mut settings = PlatformSettings::default();
    settings.checkpoints.interval_seconds = 59;
    settings.inactivity.pause_after_seconds = 86_401;
    settings.inactivity.grace_started_at = Some("invalid".into());
    settings.limits.max_sandboxes_per_user = 65_536;
    settings.limits.visitor_max_sandboxes = 65_536;
    settings.defaults.sandbox_profile.revision = 0;
    settings.defaults.workspace_profile.revision = 0;
    settings.defaults.agent_profile.revision = 0;
    for (expected, repair) in [
        (
            "checkpoints.interval_seconds must be between 60 and 86400",
            (|s: &mut PlatformSettings| s.checkpoints.interval_seconds = 60)
                as fn(&mut PlatformSettings),
        ),
        (
            "inactivity.pause_after_seconds must be between 60 and 86400",
            |s: &mut PlatformSettings| s.inactivity.pause_after_seconds = 86_400,
        ),
        (
            "inactivity.grace_started_at must be RFC3339",
            |s: &mut PlatformSettings| {
                s.inactivity.grace_started_at = Some("2026-01-02T03:04:05Z".into())
            },
        ),
        (
            "limits.max_sandboxes_per_user must be between 0 and 65535",
            |s: &mut PlatformSettings| s.limits.max_sandboxes_per_user = 65_535,
        ),
        (
            "limits.visitor_max_sandboxes must be between 0 and 65535",
            |s: &mut PlatformSettings| s.limits.visitor_max_sandboxes = 65_535,
        ),
        (
            "defaults.sandbox_profile.revision must be greater than zero",
            |s: &mut PlatformSettings| s.defaults.sandbox_profile.revision = 1,
        ),
        (
            "defaults.workspace_profile.revision must be greater than zero",
            |s: &mut PlatformSettings| s.defaults.workspace_profile.revision = 1,
        ),
        (
            "defaults.agent_profile.revision must be greater than zero",
            |s: &mut PlatformSettings| s.defaults.agent_profile.revision = 1,
        ),
    ] {
        assert_eq!(
            settings.validate(),
            Err(CoreError::InvalidRequest(expected.into()))
        );
        repair(&mut settings);
    }
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn agent_opens_get_one_third_of_the_smaller_capacity() {
    assert_eq!(agent_open_limit(0, 40), 1);
    assert_eq!(agent_open_limit(91, 8), 2);
    assert_eq!(agent_open_limit(8, 91), 2);
    assert_eq!(agent_open_limit(120, 412), 40);
    assert_eq!(agent_open_limit(usize::MAX, usize::MAX), 41);
}

#[test]
fn owner_override_precedes_default_and_is_capped() {
    let inherited = SandboxQuotaOverride {
        revision: 2,
        limit: None,
    };
    let override_cap = SandboxQuotaOverride {
        revision: 2,
        limit: Some(30),
    };
    let stopped = SandboxQuotaOverride {
        revision: 2,
        limit: Some(0),
    };
    assert_eq!(inherited.effective_limit(10, None), 10);
    assert_eq!(inherited.effective_limit(10, Some(4)), 4);
    assert_eq!(override_cap.effective_limit(10, None), 30);
    assert_eq!(override_cap.effective_limit(10, Some(20)), 20);
    assert_eq!(override_cap.effective_limit(10, Some(40)), 30);
    assert_eq!(override_cap.effective_limit(10, Some(0)), 0);
    assert_eq!(stopped.effective_limit(10, None), 0);
}

#[test]
fn inherited_profile_reference_precedes_retirement_and_visibility() {
    let owner = SubjectId::new("owner-a");
    let other = SubjectId::new("owner-b");
    use ProfileVisibility::*;
    assert!(reference_is_readable(&owner, &other, Private, true, true));
    assert!(!reference_is_readable(&owner, &other, Public, true, false));
    assert!(!reference_is_readable(&owner, &owner, Private, true, false));
    assert!(reference_is_readable(&owner, &owner, Private, false, false));
    assert!(reference_is_readable(&owner, &other, Public, false, false));
    assert!(!reference_is_readable(
        &owner, &other, Private, false, false
    ));
}

#[test]
fn invalid_warmup_count_precedes_private_visibility() {
    let mut settings = SandboxProfileAvailability {
        warmup_enabled: true,
        warmup_count: 6,
        always_keep_alive: false,
    };
    let error = settings.validate(ProfileVisibility::Private).unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid_warmup_count: availability.warmup_count"
    );
    settings.warmup_count = 5;
    let error = settings.validate(ProfileVisibility::Private).unwrap_err();
    assert_eq!(
        error.to_string(),
        "warmup_requires_public_profile: availability.warmup_enabled"
    );
    assert_eq!(settings.validate(ProfileVisibility::Public), Ok(()));
    settings.warmup_count = 0;
    assert_eq!(
        settings
            .validate(ProfileVisibility::Public)
            .unwrap_err()
            .to_string(),
        "invalid_warmup_count: availability.warmup_count"
    );
}

#[test]
fn activity_bson_retains_key_order_and_exclusive_cursor_precedence() {
    let at = DateTime::from_millis(12);
    let before = DateTime::from_millis(13);
    let bound = recorded_range_bound(13, true);
    assert_eq!(
        bound,
        doc! {"recorded_at": before, "_id": Bson::MinKey, "record.action": Bson::MaxKey}
    );
    assert_eq!(
        bound.keys().collect::<Vec<_>>(),
        ["recorded_at", "_id", "record.action"]
    );
    assert_eq!(
        recorded_range_start(Some((at, "act-a")), Some(13), true),
        Some(doc! {"recorded_at": at, "_id": "act-a", "record.action": Bson::MaxKey})
    );
    assert_eq!(
        recorded_range_start(Some((before, "act-a")), Some(13), false),
        Some(doc! {"recorded_at": before, "_id": Bson::MinKey})
    );
    assert_eq!(recorded_range_start(None, None, false), None);
    assert_eq!(
        recorded_range_bound(i64::MIN, false),
        doc! {"recorded_at": DateTime::from_millis(i64::MIN), "_id": Bson::MinKey}
    );
}

#[test]
fn model_listing_sorts_selectable_ids_and_preserves_label_precedence() {
    assert_eq!(
        parse(br#"{"data":[{"id":"gpt-9","name":"Fallback","display_name":" "},{"id":"image-3"},{"id":"gpt-3","display_name":"Preferred","name":"Unused"},{"id":"codex-auto-review"}]}"#),
        Ok(vec![
            CatalogueModel { id: "codex-auto-review".into(), label: "codex-auto-review".into() },
            CatalogueModel { id: "gpt-3".into(), label: "Preferred".into() },
            CatalogueModel { id: "gpt-9".into(), label: "Fallback".into() },
        ])
    );
    assert_eq!(
        parse(br#"{"data":[{"id":"image-3"},{"id":"image-3"}]}"#),
        Err(InvalidCatalogue)
    );
}

#[test]
fn model_catalogue_preserves_utf8_and_control_boundaries() {
    let exact = "é".repeat(128);
    let body = serde_json::to_vec(&serde_json::json!({"data": [
        {"id": "gpt-1", "display_name": exact.clone(), "name": "Unused"},
        {"id": "gpt-2", "display_name": exact.clone() + "x", "name": "Long fallback"},
        {"id": "gpt-3", "display_name": "a\u{80}b", "name": "Control fallback"},
        {"id": "gpt-4", "display_name": "\u{2003}Title", "name": "Whitespace fallback"},
        {"id": "gpt-5", "display_name": "A"}
    ]}))
    .unwrap();
    let labels: Vec<_> = parse(&body)
        .unwrap()
        .into_iter()
        .map(|model| model.label)
        .collect();
    assert_eq!(
        labels,
        [
            exact,
            "Long fallback".into(),
            "Control fallback".into(),
            "Whitespace fallback".into(),
            "A".into()
        ]
    );
    assert_eq!(
        parse(br#"{"data":[{"id":"gpt-1\u0080"}]}"#),
        Err(InvalidCatalogue)
    );
}

#[test]
fn model_listing_selects_only_the_documented_ids() {
    let catalogue = br#"{"data":[
        {"id":"gpt-8._-A"},
        {"id":"gpt-0"},
        {"id":"codex-auto-review"},
        {"id":"gpt-"},
        {"id":"gpt-A"},
        {"id":"gpt-8/"},
        {"id":"gpt-8\u00e9"},
        {"id":"GPT-8"},
        {"id":"codex-auto-review-1"}
    ]}"#;
    assert_eq!(
        parse(catalogue).unwrap(),
        vec![
            CatalogueModel {
                id: "codex-auto-review".into(),
                label: "codex-auto-review".into(),
            },
            CatalogueModel {
                id: "gpt-0".into(),
                label: "gpt-0".into(),
            },
            CatalogueModel {
                id: "gpt-8._-A".into(),
                label: "gpt-8._-A".into(),
            },
        ]
    );
}

#[test]
fn settings_bson_masks_stale_attribution_and_has_a_separate_open_limit() {
    let mut settings = PlatformSettings::default();
    settings.concurrency.agent_open_concurrency = Some(3);
    let pipeline = update_pipeline(1, &settings, None).unwrap();
    let set = pipeline[0].get_document("$set").unwrap();
    assert_eq!(
        set.get_document("agent_open_concurrency").unwrap(),
        &doc! {"$literal": 3_i32}
    );
    let contents = set
        .get_document("settings")
        .unwrap()
        .get_document("$literal")
        .unwrap();
    assert!(!contents.contains_key("concurrency"));
    let row = doc! {
        "_id": "platform",
        "document_schema_version": 1_i64,
        "settings": contents.clone(),
        "agent_open_concurrency": 3_i32,
        "revision": 2_i64,
        "setting_changes": {
            "coverage_revision": 1_i64,
            "entries": {
                "agent_log_retention": {
                    "actor": "operator-a", "at": "2026-01-02T03:04:05Z", "revision": 1_i64,
                },
            },
        },
    };
    let schema = |version| {
        if version == 1 {
            Ok(())
        } else {
            Err(StoreError::Malformed("schema".into()))
        }
    };
    let stored = read_settings(row.clone(), schema).unwrap();
    assert_eq!(stored.revision, 2);
    assert_eq!(stored.settings, settings);
    assert!(stored.changes.is_empty());
    let mut current = row.clone();
    current.insert("revision", 1_i64);
    assert_eq!(
        read_settings(current, schema).unwrap().changes["agent_log_retention"].actor,
        SubjectId::new("operator-a")
    );
    for (stored, expected) in [(0_i64, 0), (i64::MAX, 9_223_372_036_854_775_807)] {
        let mut boundary = row.clone();
        boundary.insert("revision", stored);
        assert_eq!(read_settings(boundary, schema).unwrap().revision, expected);
    }
    for stored in [-1_i64, i64::MIN] {
        let mut negative = row.clone();
        negative.insert("revision", stored);
        assert_eq!(
            read_settings(negative, schema).unwrap_err(),
            StoreError::Malformed("platform settings revision must not be negative".into())
        );
    }
    let mut unknown_schema = row;
    unknown_schema.insert("document_schema_version", 2_i64);
    unknown_schema.insert("revision", -1_i64);
    assert_eq!(
        read_settings(unknown_schema, schema).unwrap_err(),
        StoreError::Malformed("schema".into())
    );
}

#[test]
fn settings_concurrency_uses_the_grouped_limits_and_separate_open_limit() {
    use cma_platform::platform::ConcurrencySettings;
    use cma_platform::settings_storage::{from_doc, SettingsDoc};

    let document = SettingsDoc {
        id: "platform".into(),
        document_schema_version: 1,
        settings: PlatformSettings {
            concurrency: ConcurrencySettings {
                ordinary_relay_requests: Some(2),
                file_preview_concurrency: Some(4),
                agent_open_concurrency: Some(6),
            },
            ..PlatformSettings::default()
        },
        concurrency: ConcurrencySettings {
            ordinary_relay_requests: Some(7),
            file_preview_concurrency: Some(5),
            agent_open_concurrency: Some(12),
        },
        agent_open_concurrency: Some(3),
        revision: 1,
        setting_changes: None,
    };
    let stored = from_doc(document.clone(), |_| Ok(())).unwrap();
    assert_eq!(
        stored.settings.concurrency,
        ConcurrencySettings {
            ordinary_relay_requests: Some(7),
            file_preview_concurrency: Some(5),
            agent_open_concurrency: Some(3),
        },
    );
    let stored = from_doc(
        SettingsDoc {
            agent_open_concurrency: None,
            ..document
        },
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(
        stored.settings.concurrency,
        ConcurrencySettings {
            ordinary_relay_requests: Some(7),
            file_preview_concurrency: Some(5),
            agent_open_concurrency: None,
        },
    );
}

#[test]
fn platform_bootstrap_only_changes_the_initial_visitor_cap() {
    let regular = InitialSettings::new(false).platform();
    let opted_in = InitialSettings::new(true).platform();
    assert_eq!(regular.limits.visitor_max_sandboxes, 1);
    assert_eq!(opted_in.limits.visitor_max_sandboxes, 2);
    assert_eq!(
        serde_json::to_value(&opted_in.limits).unwrap(),
        json!({
            "max_sandboxes_per_user": 10,
            "visitor_max_sandboxes": 2,
            "visitor_max_launches_per_day": 5,
        })
    );
}

#[path = "boundary/catalogue_credential_policy.rs"]
mod catalogue_credential_policy;

#[path = "boundary/catalogue_http.rs"]
mod catalogue_http;
#[path = "boundary/operator.rs"]
mod operator;

#[test]
fn budget_levels_preserve_order_rounding_and_reserve() {
    use cma_platform::budget::{BudgetError, CloudSpendPolicy, PlatformBudgetPolicy, SpendLevels};
    let mut policy = PlatformBudgetPolicy {
        period_cap: 101,
        period_start: "1970-01-01T00:00:07Z".into(),
        period_end: "1970-01-01T00:00:08Z".into(),
        warning_percent: 80,
        stop_percent: 90,
        protected_reserve: 4,
        lag_allowance: 3,
        cloud: None,
    };
    assert_eq!(policy.period_bounds(), Ok((7, 8)));
    assert_eq!(
        policy.levels(),
        Ok(SpendLevels {
            warning: 80,
            stop: 90,
            disposable: 83
        })
    );
    policy.period_end = policy.period_start.clone();
    assert_eq!(policy.period_bounds(), Err(BudgetError::InvalidPolicy));
    policy.protected_reserve = 87;
    assert_eq!(policy.levels(), Err(BudgetError::InvalidPolicy));
    policy.period_end = "1970-01-01T00:00:08Z".into();
    policy.protected_reserve = 4;
    policy.warning_percent = 0;
    assert_eq!(policy.validate(), Err(BudgetError::InvalidPolicy));
    let cloud = CloudSpendPolicy {
        run_rate_units_per_day: 1,
        max_observation_age_seconds: 0,
    };
    assert_eq!(cloud.validate(), Err(BudgetError::InvalidPolicy));
}

#[test]
fn budget_period_binds_the_start_and_end_to_exact_utc_seconds() {
    use cma_platform::budget::{BudgetError, PlatformBudgetPolicy};

    let base = PlatformBudgetPolicy {
        period_cap: 101,
        period_start: "1970-01-01T00:00:00Z".into(),
        period_end: "1970-01-02T00:00:00Z".into(),
        warning_percent: 80,
        stop_percent: 90,
        protected_reserve: 4,
        lag_allowance: 3,
        cloud: None,
    };
    assert_eq!(base.period_bounds(), Ok((0, 86_400)));
    assert_eq!(base.validate(), Ok(()));

    for (case, start, end) in [
        ("reversed", "1970-01-02T00:00:00Z", "1970-01-01T00:00:00Z"),
        ("equal", "1970-01-01T00:00:00Z", "1970-01-01T00:00:00Z"),
        (
            "leading space",
            " 1970-01-01T00:00:00Z",
            "1970-01-02T00:00:00Z",
        ),
        (
            "non-leap date",
            "1970-02-29T00:00:00Z",
            "1970-03-01T00:00:00Z",
        ),
        (
            "offset",
            "1970-01-01T00:00:00Z",
            "1970-01-02T00:00:00+00:00",
        ),
        ("fraction", "1970-01-01T00:00:00Z", "1970-01-02T00:00:00.1Z"),
    ] {
        let policy = PlatformBudgetPolicy {
            period_start: start.into(),
            period_end: end.into(),
            ..base.clone()
        };
        assert_eq!(
            policy.period_bounds(),
            Err(BudgetError::InvalidPolicy),
            "{case}"
        );
        assert_eq!(policy.validate(), Err(BudgetError::InvalidPolicy), "{case}");
    }
}

#[test]
fn auth_mode_diagnostics_omit_the_provider_secret() {
    use cma_platform::auth_mode::AuthMode;
    let mode = AuthMode::Provider {
        base_url: "https://internal.example.test".into(),
        client_id: "example-client".into(),
        client_secret: "test-only-secret".into(),
        public_url: "https://public.example.test".into(),
    };
    assert_eq!(format!("{mode:?}"), "Provider { base_url: \"https://internal.example.test\", client_id: \"example-client\", client_secret: \"<redacted>\", public_url: \"https://public.example.test\" }");
    assert_eq!(
        format!(
            "{:?}",
            AuthMode::Trusted {
                subject: "test-owner".into()
            }
        ),
        "Trusted { subject: \"test-owner\" }"
    );
}

#[test]
fn model_listing_count_includes_unselectable_rows() {
    let mut rows = (0..1000)
        .map(|i| json!({"id": format!("image-{i}")}))
        .collect::<Vec<_>>();
    assert_eq!(
        parse(&serde_json::to_vec(&json!({"data": rows})).unwrap()),
        Ok(vec![])
    );
    rows.push(json!({"id": "gpt-9"}));
    assert_eq!(
        parse(&serde_json::to_vec(&json!({"data": rows})).unwrap()),
        Err(InvalidCatalogue)
    );
}

#[test]
fn profile_commands_preserve_byte_and_heredoc_boundaries() {
    use cma_platform::profiles::{validate_command, ProfileError};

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
fn internal_profiles_require_private_visibility() {
    use cma_platform::profiles::{
        AgentProfile, ProfileCapacityBounds, ProfileError, ProfileVisibility, SandboxProfile,
        WorkspaceProfile,
    };

    let make = |id, draft| {
        json!({
            "internal": true,
            "id": id,
            "owner": "publisher",
            "name": "Research",
            "description": "",
            "visibility": "public",
            "draft": draft,
            "draft_version": 1,
            "created_at": "2026-01-02T03:04:05Z",
            "updated_at": "2026-01-02T03:04:05Z"
        })
    };
    let mut agent: AgentProfile = serde_json::from_value(make(
        "agp_privacy",
        json!({"thinking_effort": "high", "permission_level": "guarded"}),
    ))
    .unwrap();
    let mut workspace: WorkspaceProfile = serde_json::from_value(make(
        "wsp_privacy",
        json!({"location": {"type": "directory", "name": "research"}, "name": "research"}),
    ))
    .unwrap();
    let mut sandbox: SandboxProfile = serde_json::from_value(make(
        "sbp_privacy",
        serde_json::to_value(sandbox_content()).unwrap(),
    ))
    .unwrap();
    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 8_000,
        min_memory_mib: 128,
        max_memory_mib: 16_384,
    };
    for result in [
        agent.validate(),
        workspace.validate(),
        sandbox.validate(bounds),
    ] {
        assert_eq!(
            result,
            Err(ProfileError::new(
                "internal_profile_must_be_private",
                "visibility"
            ))
        );
    }
    agent.visibility = ProfileVisibility::Private;
    workspace.visibility = ProfileVisibility::Private;
    sandbox.visibility = ProfileVisibility::Private;
    sandbox.availability.warmup_count = 0;
    assert_eq!(
        sandbox.validate(bounds),
        Err(ProfileError::new(
            "invalid_warmup_count",
            "availability.warmup_count"
        ))
    );
    sandbox.availability.warmup_count = 1;
    assert_eq!(agent.validate(), Ok(()));
    assert_eq!(workspace.validate(), Ok(()));
    assert_eq!(sandbox.validate(bounds), Ok(()));
    agent.internal = false;
    agent.visibility = ProfileVisibility::Public;
    assert_eq!(agent.validate(), Ok(()));
}

#[test]
fn workspace_name_requires_an_ascii_letter_or_digit_first() {
    use cma_platform::profiles::validate_workspace_name;
    assert_eq!(validate_workspace_name("7.repo-a_b"), Ok(()));
    assert_eq!(validate_workspace_name(&"a".repeat(64)), Ok(()));
    for invalid in ["", "_a", ".a", "-a", "a/b", "é", &"a".repeat(65)] {
        assert_eq!(
            validate_workspace_name(invalid).unwrap_err().to_string(),
            "invalid_workspace_name: name"
        );
    }
}

fn sandbox_content() -> cma_platform::profiles::SandboxProfileContent {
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
fn existing_grants_preserve_the_legacy_model_connection_until_replaced() {
    use cma_platform::profiles::ModelAccess;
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
fn cross_owner_effects_require_confirmation_for_the_exact_revision() {
    use cma_platform::profiles::{require_trust_confirmation, MarketplaceError, TrustConfirmation};
    let owner = SubjectId::new("owner-a");
    let other = SubjectId::new("owner-b");
    let verify = |consumer, effects, confirmation| {
        require_trust_confirmation(&owner, consumer, effects, "revision-a", confirmation)
    };
    assert_eq!(verify(&owner, true, None), Ok(None));
    assert_eq!(verify(&other, false, None), Ok(None));
    assert_eq!(
        verify(&other, true, Some("revision-a")),
        Ok(Some(TrustConfirmation {
            commands_digest: "revision-a".into()
        }))
    );
    for invalid in [None, Some("revision-b")] {
        assert_eq!(
            verify(&other, true, invalid),
            Err(MarketplaceError::TrustConfirmationRequired {
                commands_digest: "revision-a".into()
            })
        );
    }
}

#[test]
fn agent_content_reports_the_first_invalid_field() {
    use cma_platform::profiles::{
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
    use cma_platform::profiles::valid_runtime_image;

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
    use cma_platform::profiles::{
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
fn budget_errors_preserve_client_codes() {
    use cma_platform::budget::BudgetError;

    for (error, code) in [
        (BudgetError::OwnerExhausted, "owner_budget_exhausted"),
        (BudgetError::TurnExhausted, "turn_budget_exhausted"),
        (BudgetError::Unavailable, "budget_unavailable"),
        (BudgetError::InvalidPolicy, "budget_unavailable"),
        (BudgetError::PlatformExhausted, "platform_budget_exhausted"),
    ] {
        assert_eq!(error.code(), code);
    }
}

#[test]
fn budget_owner_override_precedes_the_enabled_default() {
    use cma_platform::budget::{
        BudgetPolicy, BudgetSettings, OwnerBudgetPolicy, PlatformBudgetPolicy,
    };
    use cma_types::SubjectId;

    let owner = SubjectId::new("owner-with-override");
    let other = SubjectId::new("owner-with-default");
    let default = BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 1,
        day_timezone: "UTC".into(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    };
    let mut settings = BudgetSettings {
        enabled: true,
        platform: Some(PlatformBudgetPolicy {
            period_cap: 1_000,
            period_start: "2026-01-01T00:00:00Z".into(),
            period_end: "2026-02-01T00:00:00Z".into(),
            warning_percent: 80,
            stop_percent: 90,
            protected_reserve: 4,
            lag_allowance: 3,
            cloud: None,
        }),
        owners: vec![OwnerBudgetPolicy {
            owner: owner.clone(),
            policy: BudgetPolicy {
                owner_day_limit: 180,
                turn_limit: 50,
                ..default.clone()
            },
        }],
        default_policy: Some(default),
        request_models: Vec::new(),
    };
    let limits = |policy: &BudgetPolicy| (policy.owner_day_limit, policy.turn_limit);

    assert_eq!(settings.validate(), Ok(()));
    assert_eq!(settings.for_owner(&owner).map(limits), Some((180, 50)));
    assert_eq!(settings.for_owner(&other).map(limits), Some((100, 30)));
    settings.owners.push(OwnerBudgetPolicy {
        owner: owner.clone(),
        policy: BudgetPolicy {
            owner_day_limit: 45,
            turn_limit: 7,
            ..settings.owners[0].policy.clone()
        },
    });
    assert_eq!(settings.for_owner(&owner).map(limits), Some((180, 50)));
    settings.owners.pop();
    settings.enabled = false;
    assert_eq!(settings.for_owner(&owner), None);
    assert_eq!(settings.for_owner(&other), None);
    settings.enabled = true;
    settings.default_policy = None;
    assert_eq!(settings.for_owner(&owner).map(limits), Some((180, 50)));
    assert_eq!(settings.for_owner(&other), None);
}

#[test]
fn budget_settings_preserve_completeness_uniqueness_and_limits() {
    use cma_platform::budget::{
        BudgetError, BudgetPolicy, BudgetSettings, OwnerBudgetPolicy, PlatformBudgetPolicy,
        RequestModelPolicy,
    };

    let policy = BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 1,
        day_timezone: "UTC".into(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    };
    let mut settings = BudgetSettings::default();
    assert_eq!(settings.validate(), Ok(()));
    settings.enabled = true;
    assert_eq!(settings.validate(), Err(BudgetError::InvalidPolicy));
    settings.default_policy = Some(policy.clone());
    assert_eq!(settings.validate(), Err(BudgetError::InvalidPolicy));
    settings.platform = Some(PlatformBudgetPolicy {
        period_cap: 101,
        period_start: "2026-01-01T00:00:00Z".into(),
        period_end: "2026-02-01T00:00:00Z".into(),
        warning_percent: 80,
        stop_percent: 90,
        protected_reserve: 4,
        lag_allowance: 3,
        cloud: None,
    });
    assert_eq!(settings.validate(), Ok(()));
    settings.default_policy = None;
    assert_eq!(settings.validate(), Err(BudgetError::InvalidPolicy));

    let owner = |name: String| OwnerBudgetPolicy {
        owner: SubjectId::new(name),
        policy: policy.clone(),
    };
    settings.owners.push(owner("\u{2003}".into()));
    assert_eq!(settings.validate(), Err(BudgetError::InvalidPolicy));
    settings.owners[0] = owner(" a ".into());
    assert_eq!(settings.validate(), Ok(()));
    settings.owners.push(owner(" a ".into()));
    assert_eq!(settings.validate(), Err(BudgetError::InvalidPolicy));

    settings.owners = (0..1024)
        .map(|index| owner(format!("owner-{index}")))
        .collect();
    assert_eq!(settings.validate(), Ok(()));
    settings.owners.push(owner("owner-overflow".into()));
    assert_eq!(settings.validate(), Err(BudgetError::InvalidPolicy));
    settings.owners.pop();

    let model = |name| RequestModelPolicy {
        model: name,
        input_overhead_tokens: 1,
    };
    settings.request_models = (0..64).map(|index| model(format!("gpt-{index}"))).collect();
    assert_eq!(settings.validate(), Ok(()));
    settings.request_models.push(model("gpt-64".into()));
    assert_eq!(settings.validate(), Err(BudgetError::InvalidPolicy));
    settings.request_models.pop();
    settings.request_models[63] = model("gpt-0".into());
    assert_eq!(settings.validate(), Err(BudgetError::InvalidPolicy));
}

#[test]
fn budget_value_and_headroom_preserve_exact_limits() {
    use cma_platform::budget::{BudgetError, BudgetPolicy};
    let policy = BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 1,
        day_timezone: "UTC".into(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    };
    assert_eq!(policy.value_usage(2, 3), Ok(13));
    assert_eq!(
        policy.value_usage(u64::MAX, 3),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(policy.require_turn_headroom(25), Ok(()));
    assert_eq!(
        policy.require_turn_headroom(26),
        Err(BudgetError::TurnExhausted)
    );
    assert_eq!(
        policy.require_turn_headroom(u64::MAX),
        Err(BudgetError::TurnExhausted)
    );
}

#[test]
fn budget_policy_validates_policy_bounds_before_valuation() {
    use cma_platform::budget::{BudgetError, BudgetPolicy};
    let mut policy = BudgetPolicy {
        owner_day_limit: 9_007_199_254_740_991,
        turn_limit: 5,
        max_calls_per_turn: 4_294_967_295,
        day_timezone: "UTC".into(),
        input_token_units: 1,
        output_token_units: 9_007_199_254_740_991,
        max_unobserved_units: 4,
        usage_timeout_seconds: 300,
    };
    assert_eq!(policy.validate(), Ok(()));
    policy.turn_limit = 4;
    assert_eq!(policy.validate(), Err(BudgetError::InvalidPolicy));
    policy.turn_limit = 5;
    policy.owner_day_limit += 1;
    assert_eq!(policy.validate(), Err(BudgetError::InvalidPolicy));
}

#[test]
fn request_model_policy_preserves_name_and_overhead_bounds() {
    use cma_platform::budget::{BudgetError, RequestModelPolicy};

    let exact_name = "é".repeat(64);
    for (model, overhead, expected) in [
        ("gpt-9".into(), 1, Ok(())),
        (exact_name.clone(), 1_048_576, Ok(())),
        (exact_name.clone() + "x", 1, Err(BudgetError::InvalidPolicy)),
        (String::new(), 1, Err(BudgetError::InvalidPolicy)),
        ("\u{2003}".into(), 1, Err(BudgetError::InvalidPolicy)),
        ("gpt-9\u{2003}".into(), 1, Err(BudgetError::InvalidPolicy)),
        ("gpt-9".into(), 0, Err(BudgetError::InvalidPolicy)),
        (exact_name, 1_048_577, Err(BudgetError::InvalidPolicy)),
    ] {
        assert_eq!(
            RequestModelPolicy {
                model,
                input_overhead_tokens: overhead
            }
            .validate(),
            expected
        );
    }
}

#[test]
fn budget_quote_binds_model_fingerprint_and_token_units() {
    use cma_platform::budget::{BudgetError, BudgetPolicy, ModelRequest, RequestModelPolicy};
    let policy = BudgetPolicy {
        owner_day_limit: 1_000,
        turn_limit: 100,
        max_calls_per_turn: 1,
        day_timezone: "UTC".into(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    };
    let model = RequestModelPolicy {
        model: "example-model".into(),
        input_overhead_tokens: 7,
    };
    let mut request = ModelRequest {
        model: "example-model".into(),
        input_bytes: 9,
        max_output_tokens: 3,
        fingerprint: "A".repeat(64),
    };
    assert_eq!(model.quote(&policy, &request), Ok(41));
    request.input_bytes = 32_768;
    request.max_output_tokens = 4096;
    assert_eq!(model.quote(&policy, &request), Ok(77_838));
    request.input_bytes = 32_769;
    assert_eq!(
        model.quote(&policy, &request),
        Err(BudgetError::Unavailable)
    );
    request.input_bytes = 9;
    request.fingerprint.replace_range(63.., "G");
    assert_eq!(
        model.quote(&policy, &request),
        Err(BudgetError::Unavailable)
    );
    request.fingerprint.replace_range(63.., "F");
    request.model = "different-model".into();
    assert_eq!(
        model.quote(&policy, &request),
        Err(BudgetError::Unavailable)
    );
    let invalid_owner = BudgetPolicy {
        day_timezone: "Not/A_Timezone".into(),
        ..policy.clone()
    };
    assert_eq!(
        model.quote(&invalid_owner, &request),
        Err(BudgetError::InvalidPolicy)
    );
    let invalid_model = RequestModelPolicy {
        input_overhead_tokens: 0,
        ..model
    };
    assert_eq!(
        invalid_model.quote(&policy, &request),
        Err(BudgetError::InvalidPolicy)
    );
}

#[test]
fn profile_digest_preserves_canonical_content_and_serialization_errors() {
    use cma_platform::profiles::{content_digest, ProfileError};
    use serde::{ser::Error, Serialize, Serializer};

    struct Unserializable;
    impl Serialize for Unserializable {
        fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(S::Error::custom("unsupported value"))
        }
    }

    assert_eq!(
        content_digest(&json!({"b": 2, "a": 1})).unwrap(),
        "43258cff783fe7036d8a43033f830adfc60ec037382473548ac742b888292777"
    );
    assert_eq!(
        content_digest(&Unserializable),
        Err(ProfileError::new("content_not_serializable", "content"))
    );
}

#[test]
fn budget_settings_wire_omits_only_an_empty_disabled_policy() {
    use cma_platform::budget::BudgetSettings;

    let bare = serde_json::to_value(PlatformSettings::default()).unwrap();
    assert!(bare.get("model_budget").is_none());
    let owner_policy = serde_json::json!({
        "owner_day_limit": 100, "turn_limit": 30, "max_calls_per_turn": 1,
        "day_timezone": "UTC", "input_token_units": 2, "output_token_units": 3,
        "max_unobserved_units": 4, "usage_timeout_seconds": 10
    });
    for budget in [
        serde_json::json!({"enabled": true, "owners": []}),
        serde_json::json!({"enabled": false, "owners": [], "platform": {
            "period_cap": 101, "period_start": "2026-01-01T00:00:00Z",
            "period_end": "2026-02-01T00:00:00Z", "warning_percent": 80,
            "stop_percent": 90, "protected_reserve": 4, "lag_allowance": 3
        }}),
        serde_json::json!({"enabled": false, "owners": [], "default_policy": owner_policy.clone()}),
        serde_json::json!({"enabled": false, "owners": [{"owner": "owner-a", "policy": owner_policy}]}),
        serde_json::json!({"enabled": false, "owners": [],
            "request_models": [{"model": "gpt-1", "input_overhead_tokens": 1}]}),
    ] {
        let settings = PlatformSettings {
            model_budget: serde_json::from_value::<BudgetSettings>(budget.clone()).unwrap(),
            ..PlatformSettings::default()
        };
        let saved = serde_json::to_value(settings).unwrap();
        assert_eq!(saved.get("model_budget"), Some(&budget));
    }
}

#[test]
fn budget_policy_wire_fields_keep_their_names_order_and_optionality() {
    use cma_platform::budget::{BudgetError, BudgetPolicy, PlatformBudgetPolicy, SpendLevels};

    let owner = concat!(
        r#"{"owner_day_limit":100,"turn_limit":30,"max_calls_per_turn":1,"day_timezone":"UTC","#,
        r#""input_token_units":2,"output_token_units":3,"max_unobserved_units":4,"usage_timeout_seconds":10}"#,
    );
    let owner_policy: BudgetPolicy = serde_json::from_str(owner).unwrap();
    assert_eq!(serde_json::to_string(&owner_policy).unwrap(), owner);
    let unknown_owner = owner.replace("owner_day_limit", "other_limit");
    assert!(serde_json::from_str::<BudgetPolicy>(&unknown_owner).is_err());

    let platform = concat!(
        r#"{"period_cap":101,"period_start":"2026-01-01T00:00:00Z","period_end":"2026-02-01T00:00:00Z","#,
        r#""warning_percent":80,"stop_percent":90,"protected_reserve":4,"lag_allowance":3}"#,
    );
    let mut platform_policy: PlatformBudgetPolicy = serde_json::from_str(platform).unwrap();
    assert_eq!(serde_json::to_string(&platform_policy).unwrap(), platform);
    let with_cloud = format!(
        r#"{},"cloud":{{"run_rate_units_per_day":2,"max_observation_age_seconds":60}}}}"#,
        platform.strip_suffix('}').unwrap()
    );
    platform_policy = serde_json::from_str(&with_cloud).unwrap();
    assert_eq!(serde_json::to_string(&platform_policy).unwrap(), with_cloud);
    assert_eq!(
        serde_json::to_string(&SpendLevels {
            warning: 80,
            stop: 90,
            disposable: 83
        })
        .unwrap(),
        r#"{"warning":80,"stop":90,"disposable":83}"#
    );
    assert_eq!(
        serde_json::to_string(&BudgetError::InvalidPolicy).unwrap(),
        r#""invalid_policy""#
    );
}

#[path = "boundary/profile_summary_query.rs"]
mod profile_summary_query;

#[path = "boundary/settings_read.rs"]
mod settings_read;

#[path = "boundary/settings_write.rs"]
mod settings_write;

#[path = "boundary/profile_summary_reader.rs"]
mod profile_summary_reader;

#[path = "boundary/profile_retirement.rs"]
mod profile_retirement;

#[path = "boundary/profile_unknown_commit.rs"]
mod profile_unknown_commit;

#[path = "boundary/profile_lookup.rs"]
mod profile_lookup;

#[path = "boundary/profile_publication_write.rs"]
mod profile_publication_write;

#[path = "boundary/profile_page_reads.rs"]
mod profile_page_reads;

#[path = "boundary/profile_index_plan.rs"]
mod profile_index_plan;

#[path = "boundary/profile_mongo_startup.rs"]
mod profile_mongo_startup;

#[path = "boundary/profile_draft_admission.rs"]
mod profile_draft_admission;

#[path = "boundary/profile_indexes.rs"]
mod profile_indexes;

#[path = "boundary/profile_retry_pause.rs"]
mod profile_retry_pause;

#[path = "boundary/profile_operator_retirement.rs"]
mod profile_operator_retirement;

#[path = "boundary/profile_operator_inventory.rs"]
mod profile_operator_inventory;

#[path = "boundary/profile_default_metadata.rs"]
mod profile_default_metadata;
#[path = "boundary/profile_default_seed.rs"]
mod profile_default_seed;

#[path = "boundary/profile_document_encoding.rs"]
mod profile_document_encoding;

#[path = "boundary/profile_aggregate_mirrors.rs"]
mod profile_aggregate_mirrors;
#[path = "boundary/profile_draft_mutation.rs"]
mod profile_draft_mutation;

#[path = "boundary/profile_draft_save.rs"]
mod profile_draft_save;
#[path = "boundary/profile_initial_write.rs"]
mod profile_initial_write;
#[path = "boundary/profile_retained_rules.rs"]
mod profile_retained_rules;
#[path = "boundary/profile_revision_reads.rs"]
mod profile_revision_reads;

#[path = "boundary/profile_authoring_service.rs"]
mod profile_authoring_service;

#[path = "boundary/profile_catalog_authorization.rs"]
mod profile_catalog_authorization;

#[path = "boundary/profile_service_trust.rs"]
mod profile_service_trust;

#[path = "boundary/profile_initial_publication_contract.rs"]
mod profile_initial_publication_contract;

#[path = "boundary/switch_storage_mongo.rs"]
mod switch_storage_mongo;

#[path = "boundary/profile_marketplace_read.rs"]
mod profile_marketplace_read;

#[test]
fn workspace_publication_names_are_exact_and_keep_order() {
    use cma_platform::rules::record_workspace_publication_name;

    let mut names = Vec::new();
    assert!(record_workspace_publication_name(
        &mut names,
        "workspace-b".into()
    ));
    assert!(record_workspace_publication_name(
        &mut names,
        "workspace-a".into()
    ));
    assert!(!record_workspace_publication_name(
        &mut names,
        "workspace-b".into()
    ));
    assert_eq!(names, ["workspace-b", "workspace-a"]);
}

#[test]
fn profile_pin_digest_requires_exact_supplied_evidence() {
    use cma_platform::rules::profile_pin_digest_matches;
    assert!(profile_pin_digest_matches(None, "stored"));
    assert!(profile_pin_digest_matches(Some("stored"), "stored"));
    assert!(!profile_pin_digest_matches(Some("other"), "stored"));
}

#[test]
fn retained_availability_fences_only_the_original_sandbox() {
    use cma_platform::rules::{retained_availability_action, RetainedAvailabilityAction::*};
    let expected = ("owner", "created", "profile");
    let observed = (Some("owner"), Some("created"), Some("profile"));
    assert_eq!(
        retained_availability_action(expected, observed, Some(true)),
        KeepAlive
    );
    assert_eq!(
        retained_availability_action(expected, observed, Some(false)),
        Fence
    );
    assert_eq!(
        retained_availability_action(expected, observed, None),
        Corrupt
    );
    for foreign in [
        (Some("other"), Some("created"), Some("profile")),
        (Some("owner"), Some("later"), Some("profile")),
        (Some("owner"), Some("created"), Some("different")),
        (None, Some("created"), Some("profile")),
    ] {
        assert_eq!(
            retained_availability_action(expected, foreign, Some(true)),
            Corrupt
        );
    }
}

#[test]
fn switch_activity_reads_back_only_duplicate_insertions() {
    use cma_platform::rules::{switch_activity_followup, SwitchActivityFollowup::*};
    assert_eq!(switch_activity_followup(None), Complete);
    assert_eq!(switch_activity_followup(Some(true)), Confirm);
    assert_eq!(switch_activity_followup(Some(false)), Refuse);
}

#[test]
fn owned_initial_agent_requires_private_current_exact_owner() {
    use cma_platform::rules::owned_initial_agent_allowed;
    assert!(owned_initial_agent_allowed(
        "owner-a", "owner-a", true, "private", false
    ));
    assert!(!owned_initial_agent_allowed(
        "owner-a", "owner-b", true, "private", false
    ));
    assert!(!owned_initial_agent_allowed(
        "owner-a", "owner-a", false, "private", false
    ));
    assert!(!owned_initial_agent_allowed(
        "owner-a", "owner-a", true, "public", false
    ));
    assert!(!owned_initial_agent_allowed(
        "owner-a", "owner-a", true, "private", true
    ));
}

#[test]
fn owned_initial_agent_content_keeps_skill_order_and_every_field() {
    use cma_platform::rules::{agent_profile_content_matches, AgentProfileContentView};
    let skills = [(0, "skill-a", Some("1")), (0, "skill-b", None)];
    let different_version = [(0, "skill-a", Some("2")), (0, "skill-b", None)];
    let reversed = [skills[1], skills[0]];
    fn view<'a>(skills: &'a [(u8, &'a str, Option<&'a str>)]) -> AgentProfileContentView<'a> {
        AgentProfileContentView {
            isolated: false,
            model: Some("model-a"),
            effort: 1,
            permission: 0,
            skills,
            prompt: "task",
        }
    }
    assert!(agent_profile_content_matches(view(&skills), view(&skills)));
    assert!(!agent_profile_content_matches(
        view(&skills),
        view(&reversed)
    ));
    assert!(!agent_profile_content_matches(
        view(&skills),
        view(&different_version)
    ));
    assert!(!agent_profile_content_matches(
        view(&skills),
        view(&skills[..1])
    ));
    let empty_version = [(0, "skill-a", Some("1")), (0, "skill-b", Some(""))];
    assert!(!agent_profile_content_matches(
        view(&skills),
        view(&empty_version)
    ));
    let absent = AgentProfileContentView {
        model: None,
        ..view(&skills)
    };
    let empty = AgentProfileContentView {
        model: Some(""),
        ..view(&skills)
    };
    assert!(!agent_profile_content_matches(absent, empty));
    for changed in [
        AgentProfileContentView {
            isolated: true,
            ..view(&skills)
        },
        AgentProfileContentView {
            model: Some("model-b"),
            ..view(&skills)
        },
        AgentProfileContentView {
            effort: 2,
            ..view(&skills)
        },
        AgentProfileContentView {
            permission: 1,
            ..view(&skills)
        },
        AgentProfileContentView {
            prompt: "different task",
            ..view(&skills)
        },
    ] {
        assert!(!agent_profile_content_matches(view(&skills), changed));
    }
}

#[test]
fn pinned_agent_roster_uses_original_slots_and_stops_at_the_first_refusal() {
    use cma_platform::profiles::{pinned_agents::admissions, AgentProfileRevision};
    use cma_platform::rules::{pinned_agent_roster_step, PinnedAgentRosterStep::*};
    use cma_types::AgentProfileId;

    fn revision(id: &str) -> AgentProfileRevision {
        AgentProfileRevision {
            profile_id: AgentProfileId(id.to_owned()),
            revision: 1,
            digest: "fixture".into(),
            published_at: "2026-01-01T00:00:00Z".into(),
            content: cma_platform::profiles::AgentProfileContent {
                isolated_agent: false,
                model: None,
                thinking_effort: cma_platform::profiles::ThinkingEffort::Low,
                permission_level: cma_platform::profiles::PermissionLevel::Guarded,
                skills: Vec::new(),
                system_prompt: String::new(),
            },
        }
    }

    assert_eq!(
        pinned_agent_roster_step(65_535, 65_536, 65_536),
        Build(65_535)
    );
    assert_eq!(pinned_agent_roster_step(65_536, 65_537, 65_537), Refuse);
    assert_eq!(pinned_agent_roster_step(65_536, 65_536, 65_536), Complete);
    let rows = [revision("one"), revision("two"), revision("three")];
    let roster = Some((rows.as_slice(), &()));
    let built = admissions(3, roster, |slot, row, _| {
        Some((slot, row.profile_id.as_str().to_owned()))
    });
    assert_eq!(
        built,
        Some(vec![
            (0, "one".into()),
            (1, "two".into()),
            (2, "three".into())
        ])
    );
    assert_eq!(admissions(4, roster, |slot, _, _| Some(slot)), None);
    let mut seen = Vec::new();
    let result = admissions(3, roster, |slot, row, _| {
        seen.push((slot, row.profile_id.as_str().to_owned()));
        (slot == 0).then_some(())
    });
    assert_eq!(result, None);
    assert_eq!(seen, [(0, "one".into()), (1, "two".into())]);
    assert_eq!(
        admissions::<(), ()>(0, None, |_, _, _| panic!("empty roster has no admission")),
        Some(vec![])
    );
    assert_eq!(
        admissions::<(), ()>(1, None, |_, _, _| panic!("missing roster has no admission")),
        None
    );
}

#[test]
fn draft_pin_reads_keep_fences_and_unresolved_placeholders_distinct() {
    use cma_platform::rules::{draft_pin_read, DraftPinRead::*};

    assert_eq!(draft_pin_read(Some(Some(true)), true, Some(true)), Refuse);
    assert_eq!(draft_pin_read(Some(Some(true)), false, Some(false)), Refuse);
    assert_eq!(draft_pin_read(None, true, None), Validate);
    assert_eq!(draft_pin_read(Some(Some(false)), false, None), ReadRevision);
    assert_eq!(
        draft_pin_read(Some(Some(false)), false, Some(true)),
        Validate
    );
    assert_eq!(
        draft_pin_read(Some(Some(false)), false, Some(false)),
        Unresolved
    );
    assert_eq!(draft_pin_read(None, false, None), Unresolved);
    assert_eq!(draft_pin_read(Some(None), false, None), ReadRevision);
}

#[test]
fn settings_write_distinguishes_readback_and_unavailable_references() {
    use cma_platform::rules::{settings_write_followup, SettingsWriteFollowup::*};
    assert_eq!(settings_write_followup::<u64, u8>(Ok(Some(3))), Decode(3));
    assert_eq!(settings_write_followup::<u64, u8>(Ok(None)), ReadConflict);
    assert_eq!(
        settings_write_followup::<u64, u8>(Err(Some((true, 5)))),
        ReadConflict
    );
    assert_eq!(
        settings_write_followup::<u64, u8>(Err(None)),
        ReferenceUnavailable
    );
    assert_eq!(
        settings_write_followup::<u64, u8>(Err(Some((false, 9)))),
        Unavailable(9)
    );
}

#[test]
fn marketplace_fork_binds_each_aggregate_before_its_revision() {
    use cma_platform::{
        profiles::MarketplaceKind::{Agent, Sandbox, Workspace},
        rules::marketplace_fork_guard_collections,
    };
    assert_eq!(
        marketplace_fork_guard_collections(Agent),
        ("agent_profiles", "agent_profile_revisions")
    );
    assert_eq!(
        marketplace_fork_guard_collections(Workspace),
        ("workspace_profiles", "workspace_profile_revisions")
    );
    assert_eq!(
        marketplace_fork_guard_collections(Sandbox),
        ("sandbox_profiles", "sandbox_profile_revisions")
    );
}

#[test]
fn inactivity_fences_only_the_observed_accepted_revision() {
    use cma_platform::rules::{inactivity_fence_action, InactivityFenceAction};

    assert_eq!(
        inactivity_fence_action(Some((42, None)), "missing"),
        InactivityFenceAction::Fence(42)
    );
    assert_eq!(
        inactivity_fence_action(Some((42, Some("grace"))), "missing"),
        InactivityFenceAction::Refuse("grace")
    );
    assert_eq!(
        inactivity_fence_action(None, "missing"),
        InactivityFenceAction::Refuse("missing")
    );
}

#[test]
fn legacy_binding_keeps_alive_only_on_positive_evidence() {
    use cma_platform::rules::binding_keeps_alive;

    assert!(binding_keeps_alive(Some(true)));
    assert!(!binding_keeps_alive(Some(false)));
    assert!(!binding_keeps_alive(None));
}

#[test]
fn catalogue_keep_alive_distinguishes_missing_explicit_and_fenced_policy() {
    use cma_platform::rules::{catalogue_keep_alive, CatalogueKeepAlive};

    assert_eq!(catalogue_keep_alive(None), CatalogueKeepAlive::ReadRetained);
    assert_eq!(
        catalogue_keep_alive(Some(true)),
        CatalogueKeepAlive::KeepAlive
    );
    assert_eq!(catalogue_keep_alive(Some(false)), CatalogueKeepAlive::Fence);
}
#[test]
fn bound_profile_revisions_keep_the_exact_identity_and_missing_refusal() {
    use cma_platform::profiles::{
        binding_revisions::BindingProfileSource, AgentProfileContent, PermissionLevel,
        ProfileStoreError, ThinkingEffort,
    };
    use cma_types::SubjectId;

    let owner = SubjectId::new("owner-a");
    let source = BindingProfileSource {
        id: "binding-a",
        owner: &owner,
        created_at: "2026-01-01T01:02:03Z",
    };
    let content = AgentProfileContent {
        isolated_agent: false,
        model: Some("gpt-6".into()),
        thinking_effort: ThinkingEffort::Medium,
        permission_level: PermissionLevel::Guarded,
        skills: vec![],
        system_prompt: "Bound agent".into(),
    };
    let revision = source.agent(&content).unwrap();
    assert_eq!(
        revision.profile_id.as_str(),
        "agp_246906f6bb1dff22da4f0e69a7515f18b2113a9ab6be3a4f5ce89b8d647b37b1"
    );
    assert_eq!(revision.revision, 1);
    assert_eq!(
        revision.digest,
        "f8ed640a9570054aafed0cedf659ffedc3f6b0637b684efb182b3ec95291cb92"
    );
    assert_eq!(revision.content, content);
    assert_eq!(revision.published_at, "2026-01-01T01:02:03Z");
    assert_eq!(source.workspace(None), Err(ProfileStoreError::NotFound));
    assert_eq!(source.sandbox(None), Err(ProfileStoreError::NotFound));
}

#[test]
fn bot_pin_plan_keeps_the_exact_read_order_and_coordinates() {
    use cma_platform::rules::{bot_profile_pins, BotProfilePin};

    assert_eq!(
        bot_profile_pins(
            ("sandbox", 1, "sd"),
            ("workspace", 2, "wd"),
            ("agent", 3, "ad")
        ),
        [
            BotProfilePin::Sandbox(("sandbox", 1, "sd")),
            BotProfilePin::Workspace(("workspace", 2, "wd")),
            BotProfilePin::Agent(("agent", 3, "ad")),
        ]
    );
}

#[test]
fn accounting_calendar_respects_local_midnight_and_epoch() {
    use cma_platform::budget::{BudgetError, BudgetPolicy};

    let policy = |zone: &str| BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 3,
        day_timezone: zone.to_owned(),
        input_token_units: 1,
        output_token_units: 2,
        max_unobserved_units: 9,
        usage_timeout_seconds: 60,
    };
    let utc = policy("UTC");
    assert_eq!(utc.day(0), Ok(0));
    assert_eq!(utc.day(86_399), Ok(0));
    assert_eq!(utc.day(86_400), Ok(1));
    assert_eq!(utc.next_reset_at(86_399), Ok(86_400));
    assert_eq!(utc.day(u64::MAX), Err(BudgetError::Unavailable));
    assert_eq!(
        policy("America/New_York").day(0),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(
        policy(&"界".repeat(43)).validate(),
        Err(BudgetError::InvalidPolicy)
    );
    for (zone, now, reset) in [
        ("America/Havana", 1_772_945_999, 1_772_946_000),
        ("America/Havana", 1_793_505_599, 1_793_505_600),
        ("Pacific/Apia", 1_325_239_199, 1_325_239_200),
    ] {
        let budget = policy(zone);
        assert_eq!(budget.next_reset_at(now), Ok(reset));
        assert_eq!(budget.day(reset - 1), budget.day(now));
        assert!(budget.day(reset).unwrap() > budget.day(now).unwrap());
    }
}

#[test]
fn budget_error_serialization_preserves_the_five_distinct_tags() {
    use cma_platform::budget::BudgetError::{self, *};

    for (error, stored) in [
        (OwnerExhausted, "\"owner_exhausted\""),
        (TurnExhausted, "\"turn_exhausted\""),
        (Unavailable, "\"unavailable\""),
        (InvalidPolicy, "\"invalid_policy\""),
        (PlatformExhausted, "\"platform_exhausted\""),
    ] {
        assert_eq!(serde_json::to_string(&error).unwrap(), stored);
        assert_eq!(serde_json::from_str::<BudgetError>(stored).unwrap(), error);
    }
    assert!(serde_json::from_str::<BudgetError>("\"budget_unavailable\"").is_err());
}

#[test]
fn request_model_wire_preserves_exact_spelling_and_overhead() {
    use cma_platform::budget::RequestModelPolicy;

    let json = r#"{"model":"Example α","input_overhead_tokens":1024}"#;
    let model: RequestModelPolicy = serde_json::from_str(json).unwrap();
    assert_eq!(model.model, "Example α");
    assert_eq!(model.input_overhead_tokens, 1024);
    assert_eq!(serde_json::to_string(&model).unwrap(), json);
    assert!(serde_json::from_str::<RequestModelPolicy>(
        r#"{"model":"Example α","input_overhead_tokens":1024,"extra":true}"#
    )
    .is_err());
}

#[test]
fn marketplace_fork_guards_preserve_storage_coordinates_and_visibility() {
    use cma_platform::profiles::mongo_marketplace::marketplace_fork_guards;
    use cma_platform::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    use cma_platform::rules::marketplace_fork_dispatch;
    use mongodb::bson::{doc, Bson};

    assert_eq!(marketplace_fork_dispatch(Agent, Workspace), None);
    for kind in [Agent, Workspace, Sandbox] {
        assert_eq!(marketplace_fork_dispatch(kind, kind), Some(kind));
    }

    let (aggregate, revision) = marketplace_fork_guards("wkp_origin", u32::MAX, 17);
    assert_eq!(
        aggregate,
        doc! {
            "_id": "wkp_origin",
            "document_schema_version": 17_i64,
            "visibility": "public",
            "record.internal": { "$ne": true },
            "retired_at": Bson::Null,
            "account_erasure_fenced": { "$ne": true },
            "record.id": "wkp_origin",
            "record.visibility": "public",
            "record.retired_at": Bson::Null,
        }
    );
    assert_eq!(
        revision,
        doc! {
            "profile_id": "wkp_origin",
            "revision": 4_294_967_295_i64,
            "document_schema_version": 17_i64,
        }
    );
}

#[test]
fn marketplace_fork_initial_values_preserve_typed_provenance() {
    use cma_platform::profiles::ProfileVisibility;
    use cma_platform::rules::marketplace_fork_initial_values;
    use cma_types::{SubjectId, WorkspaceProfileId};

    let values = marketplace_fork_initial_values(
        WorkspaceProfileId("wkp_copy".into()),
        SubjectId::new("copy-owner"),
        WorkspaceProfileId("wkp_original".into()),
        u32::MAX,
        "source description".to_owned(),
        vec!["retained draft"],
    );
    assert_eq!(values.id.as_str(), "wkp_copy");
    assert_eq!(values.owner.as_str(), "copy-owner");
    assert_eq!(
        values.forked_from,
        Some((WorkspaceProfileId("wkp_original".into()), u32::MAX))
    );
    assert_eq!(values.description, "source description");
    assert_eq!(values.draft, ["retained draft"]);
    assert_eq!(values.visibility, ProfileVisibility::Private);
    assert_eq!(values.uses_count, 0);
    assert_eq!(values.draft_version, 1);
    assert!(!values.internal);
    assert!(values.retired_at.is_none());
}

#[test]
fn marketplace_locator_keeps_the_exact_typed_address() {
    use cma_platform::profiles::{MarketplaceKind, MarketplaceLocator};
    for (locator, kind, id) in [
        (
            MarketplaceLocator::Agent(AgentProfileId("agp_exact".into())),
            MarketplaceKind::Agent,
            "agp_exact",
        ),
        (
            MarketplaceLocator::Workspace(WorkspaceProfileId("wkp_exact".into())),
            MarketplaceKind::Workspace,
            "wkp_exact",
        ),
        (
            MarketplaceLocator::Sandbox(SandboxProfileId("sbp_exact".into())),
            MarketplaceKind::Sandbox,
            "sbp_exact",
        ),
    ] {
        assert_eq!(locator.kind(), kind);
        assert_eq!(locator.as_str(), id);
    }
    let unusual = MarketplaceLocator::Agent(AgentProfileId("wkp_kept_verbatim".into()));
    assert_eq!(unusual.kind(), MarketplaceKind::Agent);
    assert_eq!(unusual.as_str(), "wkp_kept_verbatim");
}

#[test]
fn marketplace_collection_pair_keeps_aggregate_before_revision() {
    use cma_platform::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    use cma_platform::rules::marketplace_collection_pair;
    for (kind, expected) in [
        (Agent, ["a", "a-revision"]),
        (Workspace, ["w", "w-revision"]),
        (Sandbox, ["s", "s-revision"]),
    ] {
        assert_eq!(
            marketplace_collection_pair(
                kind,
                ["a", "a-revision"],
                ["w", "w-revision"],
                ["s", "s-revision"]
            ),
            expected
        );
    }
}

#[test]
fn marketplace_fork_guard_order_preserves_exact_documents() {
    use cma_platform::profiles::MarketplaceKind::Workspace;
    use cma_platform::rules::marketplace_fork_ordered_guards;

    let aggregate = doc! {"_id": "wkp_source", "visibility": "public"};
    let revision = doc! {"profile_id": "wkp_source", "revision": 17_i64};
    assert_eq!(
        marketplace_fork_ordered_guards(Workspace, aggregate.clone(), revision.clone()),
        [
            ("workspace_profiles", aggregate),
            ("workspace_profile_revisions", revision)
        ],
    );
}

#[test]
fn marketplace_revision_address_preserves_typed_provenance() {
    use cma_platform::profiles::MarketplaceKind;
    use cma_platform::rules::{marketplace_revision_address, MarketplaceRevisionAddress};
    let agent = AgentProfileId("agp_revision".into());
    let workspace = WorkspaceProfileId("wkp_revision".into());
    let sandbox = SandboxProfileId("sbp_revision".into());
    assert_eq!(
        marketplace_revision_address(MarketplaceRevisionAddress::Agent(&agent, 5, "first")),
        (MarketplaceKind::Agent, "agp_revision", 5, "first")
    );
    assert_eq!(
        marketplace_revision_address(MarketplaceRevisionAddress::Workspace(
            &workspace, 19, "middle"
        )),
        (MarketplaceKind::Workspace, "wkp_revision", 19, "middle")
    );
    assert_eq!(
        marketplace_revision_address(MarketplaceRevisionAddress::Sandbox(
            &sandbox,
            u32::MAX,
            "last"
        )),
        (MarketplaceKind::Sandbox, "sbp_revision", u32::MAX, "last")
    );
}

#[test]
fn resolved_marketplace_name_uses_the_original_revision_address() {
    use cma_platform::profiles::{
        MarketplaceKind, MarketplaceRevision, ResolvedProfileName, ResolvedProfileRevision,
        WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileRevision,
    };
    let revision = ResolvedProfileRevision {
        owner: SubjectId::new("owner"),
        name: "Saved Display Name".into(),
        revision: MarketplaceRevision::Workspace(WorkspaceProfileRevision {
            profile_id: WorkspaceProfileId("wkp_id".into()),
            revision: u32::MAX,
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "directory".into(),
                },
                name: "Authoring Name".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
            digest: "digest".into(),
            published_at: "timestamp".into(),
        }),
    };
    assert_eq!(
        revision.resolved_name(),
        ResolvedProfileName {
            kind: MarketplaceKind::Workspace,
            id: "wkp_id".into(),
            revision: u32::MAX,
            name: "Saved Display Name".into(),
        }
    );
}

#[test]
fn marketplace_use_counter_write_keeps_the_exact_mirror_and_limit() {
    use cma_platform::profiles::mongo_marketplace::marketplace_use_counter_write;

    let (filter, update) = marketplace_use_counter_write("agp_fixture", 19);
    assert_eq!(
        filter,
        doc! {
            "_id": "agp_fixture",
            "document_schema_version": 19_i64,
            "uses_count": { "$type": "long", "$gte": 0_i64 },
            "record.uses_count": { "$type": "long", "$gte": 0_i64 },
            "$expr": { "$eq": ["$uses_count", "$record.uses_count"] },
        }
    );
    let expression = doc! { "$cond": [
        { "$lt": ["$uses_count", i64::MAX] },
        { "$add": ["$uses_count", 1_i64] },
        "$uses_count",
    ] };
    assert_eq!(
        update,
        [doc! { "$set": {
            "uses_count": &expression,
            "record.uses_count": &expression,
        } }]
    );
}

#[test]
fn activity_reservation_write_uses_the_original_batch() {
    use cma_platform::rules::{activity_reservation_write, ActivityReservationWrite};
    let empty: [u32; 0] = [];
    assert!(matches!(
        activity_reservation_write(&empty),
        ActivityReservationWrite::Empty
    ));
    assert!(matches!(
        activity_reservation_write(&[17]),
        ActivityReservationWrite::Append(&17)
    ));
    let rows = [23, 15, 16];
    match activity_reservation_write(&rows) {
        ActivityReservationWrite::Reserve(batch) => assert_eq!(batch, rows),
        _ => panic!("the complete original batch must reach the batch write"),
    }
}

#[test]
fn activity_deadline_expires_at_equality() {
    use cma_platform::rules::activity_deadline_live;
    assert!(!activity_deadline_live(None));
    assert!(!activity_deadline_live(Some((0, 0))));
    assert!(activity_deadline_live(Some((0, 1))));
    assert!(activity_deadline_live(Some((1, 0))));
    assert!(activity_deadline_live(Some((u64::MAX, 999_999_999))));
}

#[test]
fn activity_reusable_batch_requires_the_retained_live_result() {
    use cma_platform::rules::activity_reusable_batch;
    assert_eq!(
        activity_reusable_batch(Some(("batch", Some("real result")))),
        Some(("batch", "real result"))
    );
    assert_eq!(
        activity_reusable_batch::<&str, &str>(Some(("stale", None))),
        None
    );
    assert_eq!(activity_reusable_batch::<&str, &str>(None), None);
}

#[test]
fn marketplace_list_selects_only_the_requested_collection() {
    use cma_platform::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    use cma_platform::rules::marketplace_list_collections;
    for kind in [Agent, Workspace, Sandbox] {
        assert_eq!(
            marketplace_list_collections(Some(kind)),
            [Some(kind), None, None]
        );
    }
    assert_eq!(
        marketplace_list_collections(None),
        [Some(Agent), Some(Workspace), Some(Sandbox)]
    );
}

#[test]
fn marketplace_list_filter_preserves_holds_search_and_publication_predicates() {
    use cma_platform::profiles::mongo_marketplace::marketplace_list_filter;
    let holds = vec!["agp_old".to_owned(), "agp_current".to_owned()];
    assert_eq!(
        marketplace_list_filter(17, &holds, Some("\u{3000} title ")),
        doc! {
            "document_schema_version": 17_i64,
            "visibility": "public",
            "record.internal": { "$ne": true },
            "retired_at": Bson::Null,
            "last_revision": { "$gt": 0_i64 },
            "latest_published_at": { "$type": "string" },
            "_id": { "$nin": ["agp_old", "agp_current"] },
            "$text": { "$search": "title" },
        }
    );
    let empty = marketplace_list_filter(17, &[], Some("  "));
    assert!(!empty.contains_key("_id"));
    assert!(!empty.contains_key("$text"));
}

#[test]
fn activity_readback_keeps_the_existing_point_and_batch_schema_guards() {
    use cma_platform::rules::activity_stored_readback;
    assert!(activity_stored_readback(1, None));
    assert!(!activity_stored_readback(2, None));
    assert!(activity_stored_readback(
        1,
        Some(("act_requested", "act_requested"))
    ));
    assert!(!activity_stored_readback(
        1,
        Some(("act_requested", "act_other"))
    ));
    assert!(!activity_stored_readback(
        0,
        Some(("act_requested", "act_requested"))
    ));
}

#[test]
fn activity_pending_write_checks_exact_id_and_unconfirmed_outcome() {
    use cma_platform::activity::ActivityId;
    use cma_platform::activity_storage::mongo::open_attempt;
    assert_eq!(
        open_attempt(&ActivityId("act_copy".into())),
        doc! {
            "_id": "act_copy",
            "record.outcome.status": "failed",
            "document_schema_version": 1_i64,
            "$expr": {"$in": [{"$type": "$document_schema_version"}, ["int", "long"]]},
            "record.outcome.code": "outcome_unconfirmed",
        }
    );
}

#[test]
fn activity_duration_keeps_full_millisecond_precision() {
    use cma_platform::rules::activity_duration_millis;
    use std::time::Duration;
    for sample in [
        Duration::ZERO,
        Duration::new(7, 999_999),
        Duration::new(7, 1_000_000),
        Duration::new(u64::MAX, 999_999_999),
    ] {
        assert_eq!(
            activity_duration_millis(sample.as_secs(), sample.subsec_nanos()),
            sample.as_millis()
        );
    }
}
