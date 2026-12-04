use super::configured;
use crate::config::feature_switches::with_bundle;

const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const PART: &str = "CHRONO_FEATURE_SWITCHES_1";
const NEXT_PART: &str = "CHRONO_FEATURE_SWITCHES_2";
const RETIRED_DIAGNOSTICS: &str = "CHRONO_BINDING_DIAGNOSTICS_ENABLED";
const ACTIVE: &str = "CHRONO_ACTIVITY_INGRESS_AUDIT_ENABLED";

#[test]
fn retired_diagnostics_values_do_not_change_startup() {
    let baseline = configured(&[]).unwrap();
    for value in ["true", "false", "", "invalid=value"] {
        let bundle = format!("{RETIRED_DIAGNOSTICS}={value}");
        for overrides in [
            vec![(RETIRED_DIAGNOSTICS, value)],
            vec![(BUNDLE, bundle.as_str()), (RETIRED_DIAGNOSTICS, "unused")],
            vec![(PART, bundle.as_str())],
        ] {
            let config = configured(&overrides).unwrap();
            assert_eq!(config.features, baseline.features);
            assert!(config.agent_manager_replicas.is_none());
        }
    }
}

#[test]
fn retired_diagnostics_never_reach_the_value_lookup() {
    for (source, names) in [
        (BUNDLE, vec![BUNDLE, RETIRED_DIAGNOSTICS]),
        (PART, vec![PART]),
        (BUNDLE, vec![RETIRED_DIAGNOSTICS]),
    ] {
        let entry = format!("{RETIRED_DIAGNOSTICS}=invalid,{ACTIVE}=true");
        let mut effective = with_bundle(
            |key| {
                // A strict environment reader would reject a non-Unicode value here.
                assert_ne!(key, RETIRED_DIAGNOSTICS);
                Ok((key == source && names.contains(&source)).then(|| entry.clone()))
            },
            names.iter().map(|name| (*name).to_owned()),
        )
        .unwrap();
        assert_eq!(effective(RETIRED_DIAGNOSTICS).unwrap(), None);
        assert_eq!(
            effective(ACTIVE).unwrap().as_deref(),
            names.contains(&source).then_some("true")
        );
    }
}

#[test]
fn retired_diagnostics_keep_bundle_structure_and_duplicate_checks() {
    let entry = format!("{RETIRED_DIAGNOSTICS}=invalid");
    let duplicated = format!("{entry},{entry}");
    let missing_value_separator = format!("{entry},{ACTIVE}");
    let unsupported = format!("{entry},CHRONO_UNKNOWN_SWITCH=true");
    let invalid_active = format!("{entry},{ACTIVE}=invalid");
    let oversized_bundle = format!("{RETIRED_DIAGNOSTICS}={}", "x".repeat(16 * 1024));
    let oversized_part = format!("{RETIRED_DIAGNOSTICS}={}", "x".repeat(4 * 1024));
    for (overrides, expected) in [
        (vec![(BUNDLE, duplicated.as_str())], "repeats"),
        (
            vec![(PART, entry.as_str()), (NEXT_PART, entry.as_str())],
            "appears in both",
        ),
        (
            vec![(BUNDLE, entry.as_str()), (PART, entry.as_str())],
            "appears in both",
        ),
        (
            vec![(BUNDLE, missing_value_separator.as_str())],
            "key=value pair",
        ),
        (vec![(PART, unsupported.as_str())], "unsupported switch"),
        (vec![(PART, invalid_active.as_str())], "to true or false"),
        (
            vec![(BUNDLE, oversized_bundle.as_str())],
            "exceeds 16384 bytes",
        ),
        (vec![(PART, oversized_part.as_str())], "exceeds 4096 bytes"),
        (
            vec![("CHRONO_FEATURE_SWITCHES_01", entry.as_str())],
            "positive integer suffix",
        ),
    ] {
        assert!(configured(&overrides).unwrap_err().contains(expected));
    }

    let result = with_bundle(
        |key| {
            assert_ne!(key, RETIRED_DIAGNOSTICS);
            Ok((key == PART).then(|| entry.clone()))
        },
        [PART.to_owned(), RETIRED_DIAGNOSTICS.to_owned()],
    );
    assert_eq!(
        result.err().unwrap(),
        format!("{RETIRED_DIAGNOSTICS} appears in both {PART} and standalone variable {RETIRED_DIAGNOSTICS}")
    );
}
