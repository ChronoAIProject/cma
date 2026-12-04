use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use super::configured;
use crate::config::feature_switches::with_bundle;
use crate::config::test_fixture::configured_with_removed_key;

const RETIRED: &str = "CHRONO_SERVICE_AUTHORIZATION_ENABLED";
const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const PART_ONE: &str = "CHRONO_FEATURE_SWITCHES_1";
const PART_TWO: &str = "CHRONO_FEATURE_SWITCHES_2";
const ACTIVE: &str = "CHRONO_ACTIVITY_INGRESS_AUDIT_ENABLED";

#[test]
fn retired_service_authorization_values_do_not_change_provider_configuration() {
    let provider = [
        ("CHRONO_AUTH_MODE", "provider"),
        ("CHRONO_NYXID_BASE_URL", "https://identity.example"),
        ("CHRONO_NYXID_CLIENT_ID", "fixture-client"),
        ("CHRONO_NYXID_CLIENT_SECRET", "fixture"),
        ("CHRONO_NYXID_PUBLIC_URL", "https://login.example"),
    ];
    let mut complete = provider.to_vec();
    complete.extend([
        (
            "CHRONO_SERVICE_AUTHORIZATION_ISSUER",
            "https://issuer.example",
        ),
        (
            "CHRONO_SERVICE_AUTHORIZATION_API_ORIGIN",
            "https://api.example",
        ),
    ]);
    let expected = configured(&complete)
        .unwrap()
        .service_authorization
        .unwrap();
    for value in ["true", "false", "", "TRUE", "1", "invalid=value"] {
        let bundle = format!("{RETIRED}={value}");
        for overrides in [
            vec![(RETIRED, value)],
            vec![(BUNDLE, bundle.as_str()), (RETIRED, "invalid")],
            vec![(PART_ONE, bundle.as_str())],
        ] {
            let settings = complete
                .iter()
                .copied()
                .chain(overrides)
                .collect::<Vec<_>>();
            let parsed = configured(&settings)
                .unwrap()
                .service_authorization
                .unwrap();
            assert_eq!(parsed.issuer, expected.issuer);
            assert_eq!(parsed.api_origin, expected.api_origin);
        }
    }
}

#[test]
fn execution_startup_requires_valid_pins_before_authentication_parsing() {
    for mode in ["provider", "trusted", "invalid"] {
        for key in [
            "CHRONO_SERVICE_AUTHORIZATION_ISSUER",
            "CHRONO_SERVICE_AUTHORIZATION_API_ORIGIN",
        ] {
            for retired in ["true", "false", "invalid"] {
                let overrides = [("CHRONO_AUTH_MODE", mode), (RETIRED, retired)];
                let error = configured_with_removed_key(&overrides, Some(key)).unwrap_err();
                assert_eq!(
                    error,
                    format!("{key} is required when service authorization is enabled")
                );

                let error = configured(&[
                    ("CHRONO_AUTH_MODE", mode),
                    (RETIRED, retired),
                    (key, "invalid"),
                ])
                .unwrap_err();
                assert_eq!(error, format!("{key} must be an HTTPS origin"));
            }
        }
    }
    let error = configured_with_removed_key(
        &[("CHRONO_SERVICE_AUTHORIZATION_ISSUER", "invalid")],
        Some("CHRONO_SERVICE_AUTHORIZATION_API_ORIGIN"),
    )
    .unwrap_err();
    assert_eq!(
        error,
        "CHRONO_SERVICE_AUTHORIZATION_ISSUER must be an HTTPS origin"
    );
}

#[test]
fn trusted_execution_startup_retains_valid_pins() {
    let pins = configured(&[("CHRONO_AUTH_MODE", "trusted")])
        .unwrap()
        .service_authorization
        .unwrap();
    assert_eq!(pins.issuer.as_str(), "https://issuer.example/");
    assert_eq!(pins.api_origin.as_str(), "https://api.example/");
}

#[test]
fn retired_service_authorization_standalone_value_is_never_requested() {
    let non_unicode = OsString::from_vec(vec![0xff]);
    let lookup = |key: &str| match key {
        RETIRED => non_unicode
            .clone()
            .into_string()
            .map(Some)
            .map_err(|_| "retired value was read".to_owned()),
        PART_ONE => Ok(Some(format!("{RETIRED}=ignored"))),
        _ => Ok(None),
    };
    let mut read = with_bundle(lookup, [RETIRED.to_owned()]).unwrap();
    assert_eq!(read(RETIRED).unwrap(), None);

    let conflict = with_bundle(lookup, [PART_ONE.to_owned(), RETIRED.to_owned()])
        .map(|_| ())
        .unwrap_err();
    assert_eq!(
        conflict,
        format!("{RETIRED} appears in both {PART_ONE} and standalone variable {RETIRED}")
    );
}

#[test]
fn retired_service_authorization_still_participates_in_bundle_structure_checks() {
    let entry = format!("{RETIRED}=ignored");
    for (overrides, expected) in [
        (vec![(BUNDLE, RETIRED)], "must be a key=value pair"),
        (
            vec![(BUNDLE, &format!("{entry},INVALID"))],
            "must be a key=value pair",
        ),
        (
            vec![(BUNDLE, &format!("{entry},UNKNOWN=true"))],
            "unsupported switch",
        ),
        (
            vec![(BUNDLE, &format!("{entry},{entry}"))],
            "entry 2 repeats",
        ),
        (
            vec![(BUNDLE, &format!("{entry},{ACTIVE}=invalid"))],
            "must set",
        ),
        (
            vec![(BUNDLE, &format!("{entry}{}", " ".repeat(16 * 1024)))],
            "exceeds 16384 bytes",
        ),
        (
            vec![(PART_ONE, &format!("{entry}{}", " ".repeat(4 * 1024)))],
            "exceeds 4096 bytes",
        ),
        (
            vec![(PART_ONE, entry.as_str()), (PART_TWO, entry.as_str())],
            "appears in both",
        ),
        (
            vec![("CHRONO_FEATURE_SWITCHES_01", entry.as_str())],
            "positive integer suffix",
        ),
    ] {
        let error = configured(&overrides).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}
