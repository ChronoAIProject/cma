use cma_agent_manager::config::{
    feature_switches::with_bundle,
    features::{flag, FeatureFlags, GRADUATED},
};
use layer2_core::SandboxId;

#[test]
fn graduated_defaults_and_startup_refusals_preserve_precedence() {
    const OBSERVE: &str = "CHRONO_AGENT_SHARED_OBSERVATION_ENABLED";
    const REPLAY: &str = "CHRONO_AGUI_BOUNDED_REPLAY_ENABLED";
    const BATCH: &str = "CHRONO_SANDBOX_BATCHED_READS_ENABLED";
    const SNAPSHOT: &str = "CHRONO_SANDBOX_SNAPSHOT_READS_ENABLED";
    const INGRESS: &str = "CHRONO_INGRESS_COORDINATOR_ENABLED";
    assert_eq!(
        GRADUATED,
        [
            "CHRONO_AGENT_CONTROL_WRITE_COORDINATION_ENABLED",
            "CHRONO_COMMAND_RECONCILE_PACING_ENABLED",
            "CHRONO_OWNERSHIP_CLEANUP_PACING_ENABLED",
            "CHRONO_SANDBOX_NATIVE_CLAIM_GUARD_ENABLED",
            "CHRONO_V2_UI_TRANSPORT_ENABLED",
        ]
    );
    for gate in GRADUATED {
        assert_eq!(flag(&mut |_| Ok(None), gate), Ok(true));
        assert_eq!(flag(&mut |_| Ok(Some("false".into())), gate), Ok(false));
    }
    assert_eq!(flag(&mut |_| Ok(None), INGRESS), Ok(false));
    let timing = |value: Option<&str>| {
        FeatureFlags::from_lookup(&mut |name| {
            Ok(if name == "CHRONO_SANDBOX_DETAIL_TIMINGS_ENABLED" {
                value.map(str::to_owned)
            } else {
                None
            })
        })
    };
    assert!(timing(None).unwrap().sandbox_detail_timings);
    assert!(!timing(Some("false")).unwrap().sandbox_detail_timings);
    assert!(timing(Some(" true")).is_err());
    let read = |enabled: &[&str]| {
        FeatureFlags::from_lookup(&mut |name| {
            Ok(enabled.contains(&name).then(|| "true".to_owned()))
        })
    };
    assert_eq!(
        read(&[OBSERVE, BATCH, INGRESS]).err().as_deref(),
        Some("CHRONO_AGENT_SHARED_OBSERVATION_ENABLED requires CHRONO_AGUI_BOUNDED_REPLAY_ENABLED")
    );
    assert_eq!(
        read(&[OBSERVE, REPLAY, BATCH, INGRESS]).err().as_deref(),
        Some("CHRONO_SANDBOX_BATCHED_READS_ENABLED requires CHRONO_SANDBOX_SNAPSHOT_READS_ENABLED")
    );
    let mut qualified = vec![
        OBSERVE,
        REPLAY,
        BATCH,
        SNAPSHOT,
        INGRESS,
        "CHRONO_RUNTIME_JSON_RETENTION_BOUNDS_ENABLED",
        "CHRONO_RUNTIME_RAW_OUTPUT_BOUNDS_ENABLED",
        "CHRONO_RUNTIME_PERMISSION_BOUNDS_ENABLED",
        "CHRONO_AGENT_LIVE_BUFFER_BUDGET_ENABLED",
    ];
    assert!(read(&qualified).is_ok());
    for index in (5..qualified.len()).rev() {
        let missing = qualified.remove(index);
        assert_eq!(
            read(&qualified).err().as_deref(),
            Some("CHRONO_INGRESS_COORDINATOR_ENABLED requires JSON retention, raw output, permission and live fragment bounds"),
        );
        qualified.insert(index, missing);
    }
}

#[test]
fn machine_update_modes_enforce_the_exact_canary() {
    let canary = SandboxId::generate();
    let other = SandboxId::generate();
    let read = |setting: Option<&str>| {
        FeatureFlags::from_lookup(&mut |name| {
            Ok(if name == "CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES" {
                setting.map(str::to_owned)
            } else {
                None
            })
        })
        .map(|flags| flags.managed_machine_updates)
    };
    let disabled = read(None).unwrap();
    assert_eq!(disabled.mode(), "disabled");
    assert!(!disabled.includes(&canary));
    let all = read(Some("all")).unwrap();
    assert_eq!(all.mode(), "all");
    assert!(all.includes(&other));
    let selected = read(Some(canary.as_str())).unwrap();
    assert_eq!(selected.mode(), "canary");
    assert!(selected.includes(&canary));
    assert!(!selected.includes(&other));
    assert_eq!(
        read(Some("sbx_F123456789abcdef0123456789abcdef"))
            .err()
            .as_deref(),
        Some("CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES requires disabled, all, or a Sandbox ID")
    );
}

#[test]
fn bundle_parts_keep_canonical_numbering_and_source_precedence() {
    const BASE: &str = "CHRONO_FEATURE_SWITCHES";
    const MODE: &str = "CHRONO_V2_UI_TRANSPORT_ENABLED";
    const PART: &str = "CHRONO_FEATURE_SWITCHES_18446744073709551615";
    const ENTRY: &str = "CHRONO_V2_UI_TRANSPORT_ENABLED=false";

    let mut base_override = with_bundle(
        |name| {
            Ok(match name {
                BASE => Some(ENTRY.into()),
                MODE => Some("true".into()),
                _ => None,
            })
        },
        [],
    )
    .ok()
    .unwrap();
    assert_eq!(base_override(MODE), Ok(Some("true".into())));

    let mut part = with_bundle(
        |name| Ok((name == PART).then(|| ENTRY.into())),
        [PART.into()],
    )
    .ok()
    .unwrap();
    assert_eq!(part(MODE), Ok(Some("false".into())));

    assert_eq!(
        with_bundle(|name| Ok((name == BASE || name == PART).then(|| ENTRY.into())), [PART.into()])
            .err().as_deref(),
        Some("CHRONO_V2_UI_TRANSPORT_ENABLED appears in both CHRONO_FEATURE_SWITCHES and CHRONO_FEATURE_SWITCHES_18446744073709551615")
    );
    assert_eq!(
        with_bundle(|name| Ok(match name {
            PART => Some(ENTRY.into()),
            MODE => Some("true".into()),
            _ => None,
        }), [PART.into()]).err().as_deref(),
        Some("CHRONO_V2_UI_TRANSPORT_ENABLED appears in both CHRONO_FEATURE_SWITCHES_18446744073709551615 and standalone variable CHRONO_V2_UI_TRANSPORT_ENABLED")
    );
    let mut requested = Vec::new();
    {
        let resolved = with_bundle(
            |name| {
                requested.push(name.to_owned());
                Ok(None)
            },
            [
                "CHRONO_FEATURE_SWITCHES_10".into(),
                "CHRONO_FEATURE_SWITCHES_2".into(),
            ],
        );
        assert!(resolved.is_ok());
    }
    assert_eq!(
        requested,
        [
            BASE,
            "CHRONO_FEATURE_SWITCHES_2",
            "CHRONO_FEATURE_SWITCHES_10"
        ]
    );
    const RETIRED: &str = "CHRONO_IMAGE_MANAGER_RETIREMENT_ENABLED";
    let mut retired = with_bundle(
        |name| Ok((name == BASE).then(|| format!("{RETIRED}=true"))),
        [],
    )
    .ok()
    .unwrap();
    assert_eq!(retired(RETIRED), Ok(None));

    const EARLY: &str = "CHRONO_FEATURE_SWITCHES_2";
    const LATE: &str = "CHRONO_FEATURE_SWITCHES_10";
    let mut requested = Vec::new();
    let duplicate_retired = with_bundle(
        |name| {
            requested.push(name.to_owned());
            Ok(matches!(name, EARLY | LATE).then(|| format!("{RETIRED}=true")))
        },
        [LATE.into(), EARLY.into()],
    )
    .err();
    assert_eq!(
        duplicate_retired.as_deref(),
        Some("CHRONO_IMAGE_MANAGER_RETIREMENT_ENABLED appears in both CHRONO_FEATURE_SWITCHES_2 and CHRONO_FEATURE_SWITCHES_10")
    );
    assert_eq!(requested, [BASE, EARLY, LATE]);

    assert_eq!(
        with_bundle(|name| Ok((name == EARLY).then(|| " ".repeat(4_097))), [EARLY.into()])
            .err()
            .as_deref(),
        Some("CHRONO_FEATURE_SWITCHES_2 exceeds 4096 bytes")
    );

    for suffix in ["0", "01", "+1", "18446744073709551616", "١"] {
        let name = format!("CHRONO_FEATURE_SWITCHES_{suffix}");
        assert_eq!(
            with_bundle(|_| Ok(None), [name]).err().as_deref(),
            Some(
                "CHRONO_FEATURE_SWITCHES_ requires a positive integer suffix without leading zeros"
            )
        );
    }
}
