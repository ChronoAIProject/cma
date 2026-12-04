use super::{configured, BUNDLE, INGRESS, PART_ONE, PART_TWO};
use crate::config::{feature_switches::with_bundle, FeatureFlags};

const RETIRED: [&str; 2] = [
    "CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED",
    "CHRONO_V2_UI_TRANSPORT_ENABLED",
];

#[test]
fn retired_responses_inputs_do_not_affect_startup() {
    let defaults = configured(&[]).unwrap().features;
    for key in RETIRED {
        for value in ["true", "false", "", "TRUE", "1", "\"true\""] {
            let bundled = format!("{key}={value}");
            for settings in [
                [(key, value), (BUNDLE, "")],
                [(BUNDLE, &bundled), (key, "ignored")],
                [(PART_ONE, &bundled), (BUNDLE, "")],
            ] {
                assert_eq!(configured(&settings).unwrap().features, defaults);
            }
        }
    }

    let [text, transport] = RETIRED;
    let both = format!("{text}=ignored,{INGRESS}=true,{transport}=ignored");
    assert!(
        configured(&[(PART_ONE, &both)])
            .unwrap()
            .activity_ingress_audit_enabled
    );
}

#[test]
fn retired_responses_values_never_reach_the_startup_lookup() {
    let [text, transport] = RETIRED;
    let original = format!("{text}=ignored");
    let numbered = format!("{transport}=ignored");
    let source = |key: &str| {
        assert!(!RETIRED.contains(&key), "unexpected value read for {key}");
        Ok(match key {
            BUNDLE => Some(original.clone()),
            PART_ONE => Some(numbered.clone()),
            _ => None,
        })
    };
    let mut lookup = with_bundle(source, [text.to_owned(), PART_ONE.to_owned()]).unwrap();
    FeatureFlags::from_lookup(&mut lookup).unwrap();
    for key in RETIRED {
        assert_eq!(lookup(key).unwrap(), None);
        let numbered = format!("{key}=ignored");
        let result = with_bundle(
            |name| match name {
                PART_ONE => Ok(Some(numbered.clone())),
                retired if RETIRED.contains(&retired) => panic!("unexpected value read"),
                _ => Ok(None),
            },
            [key.to_owned(), PART_ONE.to_owned()],
        );
        assert_eq!(
            result.err().unwrap(),
            format!("{key} appears in both {PART_ONE} and standalone variable {key}")
        );
    }
}

#[test]
fn retired_responses_names_preserve_bundle_structure_checks() {
    for key in RETIRED {
        let on = format!("{key}=true");
        let off = format!("{key}=false");
        let duplicate = format!("{on},{off}");
        for source in [BUNDLE, PART_ONE] {
            assert_eq!(
                configured(&[(source, &duplicate)]).unwrap_err(),
                format!("{source} entry 2 repeats {key}")
            );
            assert_eq!(
                configured(&[(source, key)]).unwrap_err(),
                format!("{source} entry 1 must be a key=value pair")
            );
        }
        for source in [BUNDLE, PART_ONE] {
            assert_eq!(
                configured(&[(source, &on), (PART_TWO, &off)]).unwrap_err(),
                format!("{key} appears in both {source} and {PART_TWO}")
            );
        }
        assert_eq!(
            configured(&[(PART_ONE, &on), (key, "false")]).unwrap_err(),
            format!("{key} appears in both {PART_ONE} and standalone variable {key}")
        );
        let oversized = format!("{key}={}", "x".repeat(4096));
        assert_eq!(
            configured(&[(PART_ONE, &oversized)]).unwrap_err(),
            format!("{PART_ONE} exceeds 4096 bytes")
        );
        let active = format!("{key}=ignored,{INGRESS}=TRUE");
        assert_eq!(
            configured(&[(BUNDLE, &active)]).unwrap_err(),
            format!("{BUNDLE} entry 2 must set {INGRESS} to true or false")
        );
        let unknown = format!("{key}=ignored,CHRONO_UNREGISTERED_SWITCH=true");
        assert_eq!(
            configured(&[(BUNDLE, &unknown)]).unwrap_err(),
            format!("{BUNDLE} entry 2 has an unsupported switch")
        );
    }
}
