use cma_agent_manager::config::{
    config_validation::{
        parse_service_ids, parse_u64, parse_usize, positive_u32, required, value_or,
    },
    features::FeatureFlags,
    home_backup::HomeBackupConfig,
    public_streams,
    runtime_migration::RuntimeMigrationConfig,
};

#[test]
fn configuration_scalar_boundaries() {
    let missing = &mut |_: &str| Ok(None);
    let present = |raw: &'static str| move |_: &str| Ok(Some(raw.into()));
    assert_eq!(value_or(missing, "VALUE", "default").unwrap(), "default");
    assert_eq!(value_or(&mut present(""), "VALUE", "default").unwrap(), "");
    assert_eq!(
        required(&mut present("\u{2003}"), "VALUE"),
        Err("VALUE is required".into())
    );
    assert_eq!(
        required(&mut present(" text "), "VALUE"),
        Ok(" text ".into())
    );
    assert_eq!(parse_u64("COUNT", "+0005", 5, 5), Ok(5));
    assert_eq!(parse_usize("COUNT", "+0005", 5, 5), Ok(5));
    assert_eq!(positive_u32(&mut present("+1"), "COUNT", 3, 1).unwrap().get(), 1);
    assert_eq!(
        positive_u32(&mut present("+"), "COUNT", 3, 1),
        Err("COUNT must be an unsigned integer".into())
    );
    assert_eq!(parse_usize("COUNT", "++5", 5, 5), Err("COUNT must be an unsigned integer".into()));
    assert_eq!(
        parse_u64(
            "COUNT",
            "00000000000000000000000018446744073709551615",
            0,
            u64::MAX
        ),
        Ok(u64::MAX)
    );
    assert_eq!(
        parse_u64("COUNT", "18446744073709551616", 1, 5),
        Err("COUNT must be an unsigned integer".into())
    );
    assert_eq!(
        parse_u64("COUNT", "6", 1, 5),
        Err("COUNT must be between 1 and 5".into())
    );
    assert_eq!(
        positive_u32(&mut present("0"), "COUNT", 3, 0),
        Err("COUNT must be positive".into())
    );
    assert_eq!(positive_u32(missing, "COUNT", 3, 1).unwrap().get(), 3);

    assert_eq!(public_streams::from_lookup(missing), Ok(0));
    assert_eq!(public_streams::from_lookup(&mut present("04096")), Ok(4096));
    for raw in ["+0", "4097"] {
        assert_eq!(
            public_streams::from_lookup(&mut present(raw)),
            Err("CHRONO_PUBLIC_STREAM_LIMIT must be an integer from 0 through 4096".into())
        );
    }

    let flags = |name: &str, raw: &str| {
        FeatureFlags::from_lookup(&mut |key| Ok((key == name).then(|| raw.to_owned())))
    };
    let fallback = "CHRONO_AGENT_EVENT_STREAM_FALLBACK_POLL_MS";
    assert_eq!(
        flags(fallback, "00100")
            .unwrap()
            .agent_event_stream_fallback
            .as_millis(),
        100
    );
    assert_eq!(
        flags(fallback, "4294967295")
            .unwrap()
            .agent_event_stream_fallback
            .as_millis(),
        4_294_967_295
    );
    for raw in ["+100", "99", "4294967296"] {
        assert_eq!(flags(fallback, raw).err().unwrap(), "CHRONO_AGENT_EVENT_STREAM_FALLBACK_POLL_MS must be an integer from 100 through 4294967295");
    }

    assert!(
        flags("CHRONO_AGENT_OUTPUT_QUIET_COALESCE_MAX_FRAMES", "00128")
            .unwrap()
            .quiet_output
            .is_none()
    );
    assert_eq!(
        flags("CHRONO_AGENT_OUTPUT_QUIET_COALESCE_MAX_FRAMES", "+64")
            .err()
            .unwrap(),
        "CHRONO_AGENT_OUTPUT_QUIET_COALESCE_MAX_FRAMES must be an integer in 1..=128"
    );
    assert_eq!(
        flags("CHRONO_AGENT_OUTPUT_QUIET_COALESCE_MAX_MS", "1001")
            .err()
            .unwrap(),
        "CHRONO_AGENT_OUTPUT_QUIET_COALESCE_MAX_MS must be an integer in 1..=1000"
    );

    let backup = |raw: &str| {
        HomeBackupConfig::from_lookup(
            &mut |key| Ok((key == "CHRONO_HOME_BACKUP_INTERVAL_SECONDS").then(|| raw.to_owned())),
            false,
        )
    };
    assert_eq!(backup("01800").unwrap().interval_seconds, 1800);
    assert_eq!(
        backup("+1800").unwrap_err(),
        "CHRONO_HOME_BACKUP_INTERVAL_SECONDS must be an unsigned integer"
    );
    assert_eq!(
        backup("1801").unwrap_err(),
        "CHRONO_HOME_BACKUP_INTERVAL_SECONDS must be in 1..=1800"
    );
}

#[test]
fn service_id_boundaries() {
    let services = parse_service_ids("SERVICES", " z.y, ,a_b-1,z.y ").unwrap();
    assert_eq!(
        services.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
        ["a_b-1", "z.y"]
    );
    assert_eq!(
        parse_service_ids("SERVICES", " , ").unwrap_err(),
        "SERVICES must contain between 1 and 64 services"
    );
    assert_eq!(
        parse_service_ids("SERVICES", "z,é").unwrap_err(),
        "SERVICES contains invalid service \"é\""
    );
    let max = "X".repeat(128);
    assert_eq!(
        parse_service_ids("SERVICES", &max).unwrap()[0].as_str(),
        max
    );
    let oversized = format!("{max}X");
    assert_eq!(
        parse_service_ids("SERVICES", &oversized).unwrap_err(),
        format!("SERVICES contains invalid service {oversized:?}")
    );
    let sixty_four = (0..64)
        .map(|i| format!("service-{i}"))
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(
        parse_service_ids("SERVICES", &format!("{sixty_four},service-0"))
            .unwrap()
            .len(),
        64
    );
    assert_eq!(
        parse_service_ids("SERVICES", &format!("{sixty_four},other")).unwrap_err(),
        "SERVICES must contain between 1 and 64 services"
    );
}

#[test]
fn policy_file_boundaries() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("policy.json");
    let read = || {
        RuntimeMigrationConfig::from_lookup(&mut |key| {
            Ok((key == "CHRONO_RUNTIME_MIGRATION_POLICY_FILE").then(|| path.display().to_string()))
        })
    };
    std::fs::write(&path, vec![b' '; 65_536]).unwrap();
    assert_eq!(read().unwrap_err(), "runtime migration policy malformed");
    std::fs::write(&path, vec![b' '; 65_537]).unwrap();
    assert_eq!(
        read().unwrap_err(),
        "runtime migration policy exceeds bound"
    );
}

#[test]
fn runtime_migration_rebinds_every_qualified_source_before_publication() {
    use layer2_core::sandbox::{
        runtime_desktop_process_incarnation, RuntimeMigrationPolicy,
    };

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("policy.json");
    let source = |id: &str, process: &str| serde_json::json!({
        "source_id": id,
        "adapter_version": "1",
        "policy_id": "configured-policy",
        "producer_id": "fixture-producer",
        "database_id": "fixture-database",
        "api_image": "fixture-api",
        "source_revision": "fixture-revision",
        "process_incarnation": process,
        "serving_processes": 1,
        "replica_mode": false,
        "clock_uncertainty_ms": 0,
        "coverage": "memory_fixture_v1"
    });
    let sandbox = layer2_core::SandboxId::generate();
    let raw = serde_json::json!({
        "schema_version": 1,
        "policy_id": "configured-policy",
        "deployment_id": "fixture-deployment",
        "scoped_sandboxes": [sandbox],
        "targets": [{
            "repository": "registry.example/runtime",
            "image": format!("registry.example/runtime@sha256:{}", "a".repeat(64))
        }],
        "qualified_sources": [source("first", "old-a"), source("second", "old-b")]
    });
    let read = || RuntimeMigrationConfig::from_lookup(&mut |key| Ok(match key {
        "CHRONO_RUNTIME_MIGRATION_ENABLED" => Some("true".into()),
        "CHRONO_RUNTIME_MIGRATION_POLICY_FILE" => Some(path.display().to_string()),
        "CHRONO_RUNTIME_MIGRATION_BUNDLE_FILE" => Some("bundle.json".into()),
        _ => None,
    }));
    std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    let mut expected: RuntimeMigrationPolicy = serde_json::from_value(raw.clone()).unwrap();
    for entry in &mut expected.qualified_sources {
        entry.process_incarnation = runtime_desktop_process_incarnation().to_owned();
    }
    let published = read().unwrap();
    assert!(published.enabled);
    assert_eq!(published.policy, Some(expected));
    assert_eq!(published.bundle_path.as_deref(), Some(std::path::Path::new("bundle.json")));

    let mut invalid = raw;
    invalid["qualified_sources"][1]["source_id"] = "".into();
    std::fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert_eq!(read().unwrap_err(), "runtime migration source unsupported");
}

#[test]
fn network_and_environment_lookup_preserve_boundaries() {
    use cma_agent_manager::config::{
        config_validation::{parse_networks, strict_env, validate_cloudflare_networks},
        migration::{migration_flag, migration_lookup},
    };

    const ABSENT: &str = "CMA_AGENT_MANAGER_TEST_ABSENT_NETWORK_SETTING";
    assert_eq!(strict_env(ABSENT), Ok(None));
    let mut from_env = migration_lookup().unwrap();
    assert_eq!(from_env(ABSENT), Ok(None));
    assert_eq!(
        migration_flag(&mut |_| Ok(Some("true".into())), ABSENT),
        Ok(true)
    );
    let gfe = parse_networks("NETWORKS", "192.0.2.0/24, 198.51.100.0/24,192.0.2.0/24").unwrap();
    assert_eq!(
        gfe.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["192.0.2.0/24", "198.51.100.0/24"]
    );
    assert_eq!(validate_cloudflare_networks(&gfe, &[]), Ok(()));
    assert_eq!(
        validate_cloudflare_networks(&[], &gfe),
        Err(
            "CHRONO_SERVER_CLOUDFLARE_PROXY_CIDRS must be empty or match the build-pinned set"
                .into()
        )
    );
    assert!(parse_networks("NETWORKS", "192.0.2.0/33")
        .unwrap_err()
        .starts_with("NETWORKS contains invalid network \"192.0.2.0/33\""));
}
