use super::{configured, BUNDLE, PART_ONE, PART_TWO};

const RETIRED: [&str; 2] = [
    "CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED",
    "CHRONO_V2_UI_TRANSPORT_ENABLED",
];

#[test]
fn retired_responses_inputs_are_validated_and_discarded() {
    let defaults = configured(&[]).unwrap().features;
    for key in RETIRED {
        for value in ["true", "false"] {
            let bundled = format!("{key}={value}");
            for settings in [
                vec![(key, value)],
                vec![(BUNDLE, &bundled)],
                vec![(PART_ONE, &bundled)],
                vec![
                    (BUNDLE, &bundled),
                    (key, if value == "true" { "false" } else { "true" }),
                ],
            ] {
                assert_eq!(configured(&settings).unwrap().features, defaults);
            }
        }
        for invalid in ["", "TRUE", "1", "\"true\""] {
            assert_eq!(
                configured(&[(key, invalid)]).unwrap_err(),
                format!("{key} must be true or false")
            );
            let bundled = format!("{key}={invalid}");
            for source in [BUNDLE, PART_ONE] {
                assert_eq!(
                    configured(&[(source, &bundled)]).unwrap_err(),
                    format!("{source} entry 1 must set {key} to true or false")
                );
            }
            let original = format!("{key}=true");
            assert_eq!(
                configured(&[(BUNDLE, &original), (key, invalid)]).unwrap_err(),
                format!("{key} must be true or false")
            );
        }
    }
    let [text, transport] = RETIRED;
    let both = format!("{text}=false,{transport}=false");
    assert_eq!(configured(&[(PART_ONE, &both)]).unwrap().features, defaults);
}

#[test]
fn retired_responses_inputs_preserve_duplicate_source_refusals() {
    for key in RETIRED {
        let on = format!("{key}=true");
        let off = format!("{key}=false");
        let duplicate = format!("{on},{off}");
        for source in [BUNDLE, PART_ONE] {
            assert_eq!(
                configured(&[(source, &duplicate)]).unwrap_err(),
                format!("{source} entry 2 repeats {key}")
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
    }
}
