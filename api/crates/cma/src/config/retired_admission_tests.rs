use super::super::test_fixture::{configured, configured_with};
use std::ffi::OsString;

const FLEET: &str = "CHRONO_AGENT_LOG_FLEET_PERCENT";
const AGENTS: &str = "CHRONO_AGENT_LOG_ADMISSION_AGENTS";

#[test]
fn startup_never_reads_retired_agent_log_admission_inputs() {
    let too_many = (0..17)
        .map(|i| format!("agt_{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let too_long = format!("agt_{}", "a".repeat(125));
    let fleet_values = [
        "0", "10", "50", "100", "", "false", "true", "101", "-1", "01", "all",
    ];
    let agent_values = [
        "",
        "agt_one,agt_two",
        "false",
        "true",
        "agt_one,agt_one",
        "agt_",
        "bad-id",
        &too_many,
        &too_long,
    ];
    let mut cases = vec![vec![], vec![(FLEET, "50"), (AGENTS, "agt_one")]];
    cases.extend(fleet_values.map(|value| vec![(FLEET, value)]));
    cases.extend(agent_values.map(|value| vec![(AGENTS, value)]));

    for independent in ["false", "true"] {
        let controls = [
            ("CHRONO_AGENT_LOG_SEGMENT_ADOPTION_ENABLED", independent),
            ("CHRONO_AGENT_CAPACITY_RECOVERY_ENABLED", independent),
            ("CHRONO_AGENT_TITLE_BOUNDED_READS_ENABLED", independent),
        ];
        let baseline = configured(&controls).unwrap();
        for retired_values in &cases {
            let mut input = controls.to_vec();
            input.extend_from_slice(retired_values);
            let config = configured_with(&input, None, |key, value| {
                assert!(
                    !matches!(key, FLEET | AGENTS),
                    "startup queried a retired key"
                );
                Ok(value)
            })
            .unwrap();
            assert_eq!(config.features, baseline.features);
        }
    }
}

#[cfg(unix)]
#[test]
fn startup_ignores_non_unicode_retired_admission_values() {
    use std::os::unix::ffi::OsStringExt;

    let invalid = OsString::from_vec(vec![0xff]);
    let config = configured_with(&[(FLEET, ""), (AGENTS, "")], None, |key, value| {
        if matches!(key, FLEET | AGENTS) {
            return invalid
                .clone()
                .into_string()
                .map(Some)
                .map_err(|_| "non-Unicode input".into());
        }
        Ok(value)
    })
    .unwrap();
    assert_eq!(config.features, configured(&[]).unwrap().features);
}

#[test]
fn agent_log_admission_inputs_remain_unknown_to_feature_bundles() {
    for source in ["CHRONO_FEATURE_SWITCHES", "CHRONO_FEATURE_SWITCHES_1"] {
        for key in [FLEET, AGENTS] {
            let result = configured(&[(source, &format!("{key}=true"))]);
            assert_eq!(
                result.unwrap_err(),
                format!("{source} entry 1 has an unsupported switch")
            );
        }
    }
}
