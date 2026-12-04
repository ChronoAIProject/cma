use super::*;

#[test]
fn all_57_enabled_switches_match_in_native_startup() {
    const SUBJECT: &str = "CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT";
    const MACHINE: &str = "CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES";
    let subject = "synthetic,gateway=actor\"\\é";
    let settings = all_switches("true");
    let mut standalone = settings.clone();
    standalone.extend([
        (SUBJECT, subject),
        (MACHINE, "all"),
        (INGRESS, "true"),
        ("CHRONO_V2_UI_TRANSPORT_ENABLED", "false"),
    ]);
    let bundled = format!(
        "{},{SUBJECT}={},{MACHINE}=\"all\",{INGRESS}=true,CHRONO_V2_UI_TRANSPORT_ENABLED=false",
        bundle(&settings),
        serde_json::to_string(subject).unwrap(),
    );
    let standalone = native(&standalone).unwrap();
    let bundled = native(&[(BUNDLE, &bundled)]).unwrap();
    assert_eq!(bundled.features, standalone.features);
    assert_eq!(bundled.runtime, standalone.runtime);
    assert_eq!(bundled.gateway, standalone.gateway);
    assert_eq!(
        bundled.agent_manager_replicas,
        standalone.agent_manager_replicas
    );
    assert_eq!(bundled.control_admission, standalone.control_admission);
    assert_eq!(bundled.rate_limits, standalone.rate_limits);
    let creation = |config: &Config| {
        let outcome = config.creation_outcomes.as_ref().unwrap();
        (
            outcome.deployment.clone(),
            outcome.epoch.clone(),
            outcome.first_day,
            outcome.legacy_custody,
            outcome.terminal_settlement,
            outcome.validation_settlement,
        )
    };
    assert_eq!(creation(&bundled), creation(&standalone));
    assert_eq!(
        bundled.activity_gateway_audit_subject,
        standalone.activity_gateway_audit_subject
    );
    assert_eq!(
        bundled
            .activity_gateway_audit_subject
            .as_ref()
            .unwrap()
            .as_str(),
        subject
    );
    assert_eq!(bundled.features.managed_machine_updates.mode(), "all");
    assert!(bundled.features.coordinated_ingress);
    for (key, effective) in SWITCHES {
        assert!(effective(&bundled), "bundled {key}");
        assert!(effective(&standalone), "standalone {key}");
    }
}

#[test]
fn every_switch_preserves_explicit_values_and_standalone_precedence() {
    for (key, effective) in SWITCHES {
        let mut standalone = all_switches("true");
        standalone.retain(|(name, _)| {
            *name != key
                && !(key == STARTUP_HEALTH && *name == WARM_POOL)
                && !(key == SIGNED && *name == STRICT)
        });
        standalone.push((key, "false"));
        let bundled_off = bundle(&standalone);
        assert!(
            !effective(&native(&standalone).unwrap_or_else(|error| panic!("{key}: {error}"))),
            "standalone {key}"
        );
        assert!(
            !effective(&native(&[(BUNDLE, &bundled_off)]).unwrap()),
            "bundled {key}"
        );

        standalone.last_mut().unwrap().1 = "true";
        let bundled_on = bundle(&standalone);
        assert!(
            effective(&native(&[(BUNDLE, &bundled_off), (key, "true")]).unwrap()),
            "true override of {key}"
        );
        assert!(
            !effective(&native(&[(BUNDLE, &bundled_on), (key, "false")]).unwrap()),
            "false override of {key}"
        );

        standalone.last_mut().unwrap().1 = "invalid";
        let error = native(&standalone).unwrap_err();
        assert!(error.contains(key), "{key}: {error}");
        assert_eq!(
            native(&[(BUNDLE, &bundled_on), (key, "invalid")]).unwrap_err(),
            error,
            "{key}"
        );
    }
}
