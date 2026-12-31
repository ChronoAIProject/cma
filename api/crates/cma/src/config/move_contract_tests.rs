use super::{feature_switches, StartupConfig};
use std::collections::BTreeSet;

#[test]
fn feature_bundles_preserve_empty_unknown_and_duplicate_results() {
    const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
    const FLAG: &str = "CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED";
    for raw in ["", " \t\n"] {
        let mut effective = feature_switches::with_bundle(
            |key| Ok((key == BUNDLE).then(|| raw.to_owned())),
            [BUNDLE.to_owned()],
        )
        .ok()
        .expect("an empty bundle is permitted");
        assert_eq!(effective(FLAG).unwrap(), None);
    }
    for (raw, error) in [
        (
            "CHRONO_FIXTURE_UNSUPPORTED=true",
            "CHRONO_FEATURE_SWITCHES entry 1 has an unsupported switch",
        ),
        (
            "CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED=",
            "CHRONO_FEATURE_SWITCHES entry 1 must set CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED to true or false",
        ),
        (
            "CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED=true,CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED=false",
            "CHRONO_FEATURE_SWITCHES entry 2 repeats CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED",
        ),
    ] {
        let result = feature_switches::with_bundle(
            |key| Ok((key == BUNDLE).then(|| raw.to_owned())),
            [BUNDLE.to_owned()],
        );
        assert_eq!(result.err().as_deref(), Some(error));
    }
}

#[test]
fn backend_free_startup_keeps_the_lookup_names_and_defaults() {
    let mut names = BTreeSet::new();
    let result = StartupConfig::from_lookup_with_names(
        |key| {
            names.insert(key.to_owned());
            Ok(match key {
                "CHRONO_AUTH_MODE" => Some("trusted".to_owned()),
                "CHRONO_SANDBOX_PROVIDER" => Some("none".to_owned()),
                "CHRONO_ENVIRONMENT" => Some("development".to_owned()),
                "CHRONO_MONGODB_URI" => Some("mongodb://localhost/cma".to_owned()),
                "CHRONO_DEPLOYMENT_ID" => Some("cma-test".to_owned()),
                "CHRONO_AUTH_ENCRYPTION_KEY" => {
                    Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned())
                }
                _ => None,
            })
        },
        std::iter::empty(),
    )
    .expect("the selected settings permit backend-free startup");
    let StartupConfig::BackendFree(config) = result else {
        panic!("the startup path must remain backend-free");
    };
    assert_eq!(config.server.bind.to_string(), "0.0.0.0:8080");
    assert_eq!(config.server.metrics_bind.to_string(), "0.0.0.0:9091");
    assert_eq!(config.server.public_url, "http://localhost:8080");
    assert_eq!(config.database.mongodb_database, "chrono_bot");
    assert!(names.contains("CHRONO_FEATURE_SWITCHES"));
    assert!(names.contains("CHRONO_MONGODB_URI"));
    assert!(!names.contains("CHRONO_SANDBOX_API_KEY_FILE"));
}
