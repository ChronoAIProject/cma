use super::ServiceAuthorizationConfig;

const ISSUER: &str = "CHRONO_SERVICE_AUTHORIZATION_ISSUER";
const API: &str = "CHRONO_SERVICE_AUTHORIZATION_API_ORIGIN";

fn parse(key: &str, raw: &str) -> Result<Option<ServiceAuthorizationConfig>, String> {
    ServiceAuthorizationConfig::from_lookup(
        &mut |name| {
            assert!(matches!(name, ISSUER | API));
            Ok(Some(
                if name == key {
                    raw
                } else {
                    "https://api.example"
                }
                .to_owned(),
            ))
        },
        true,
    )
}

#[test]
fn t4_rejects_pin_spelling() {
    for key in [ISSUER, API] {
        for raw in [
            " https://issuer.example",
            "https://issuer.example ",
            "https://iss\tuer.example",
            "https://iss\nuer.example",
            "https://iss\ruer.example",
            "https://issuer.example\u{a0}",
            "https://issuer.example\u{7f}",
            "https://issuer.example\0",
            "https:\\issuer.example",
            "https://issuer.example\\",
            "https://@issuer.example",
            "https:/issuer.example",
            "https:issuer.example",
            "https:///issuer.example",
            "https://",
            "https:///",
            "",
        ] {
            assert_eq!(
                parse(key, raw)
                    .err()
                    .unwrap_or_else(|| panic!("accepted {key} case {raw:?}")),
                format!("{key} must be an HTTPS origin")
            );
        }
    }
}

#[test]
fn t4_preserves_pin_origin_policy_and_normalization() {
    for key in [ISSUER, API] {
        for raw in [
            "https://issuer.example",
            "https://issuer.example/",
            "HTTPS://ISSUER.EXAMPLE",
            "https://issuer.example:443",
        ] {
            let pins = parse(key, raw).unwrap().unwrap();
            let pin = if key == ISSUER {
                pins.issuer
            } else {
                pins.api_origin
            };
            assert_eq!(pin.as_str(), "https://issuer.example/");
        }
        for raw in [
            "http://issuer.example",
            "ftp://issuer.example",
            "https://user@issuer.example",
            "https://user:password@issuer.example",
            "https://issuer.example/path",
            "https://issuer.example?",
            "https://issuer.example#",
            "https://issuer.example:65536",
        ] {
            assert_eq!(
                parse(key, raw).unwrap_err(),
                format!("{key} must be an HTTPS origin")
            );
        }
    }
    let pins = parse(ISSUER, "https://issuer.example").unwrap().unwrap();
    assert_ne!(pins.issuer.host_str(), pins.api_origin.host_str());
}

#[test]
fn t4_preserves_disabled_service_authorization_switch() {
    assert!(ServiceAuthorizationConfig::from_lookup(
        &mut |_| panic!("disabled service authorization must never read pins"),
        false,
    )
    .unwrap()
    .is_none());
    for missing in [ISSUER, API] {
        let error = ServiceAuthorizationConfig::from_lookup(
            &mut |key| {
                assert!(matches!(key, ISSUER | API));
                Ok((key != missing).then(|| "https://issuer.example".to_owned()))
            },
            true,
        )
        .unwrap_err();
        assert_eq!(
            error,
            format!("{missing} is required when service authorization is enabled")
        );
        for raw in [" https://issuer.example", "https://@issuer.example"] {
            assert_eq!(
                parse(missing, raw).unwrap_err(),
                format!("{missing} must be an HTTPS origin")
            );
        }
    }
}

#[test]
fn t4_pin_errors_do_not_echo_values() {
    for key in [ISSUER, API] {
        for raw in [
            "https://@pin-marker.example",
            "https://user-marker:secret-marker@pin-marker.example",
            " https://pin-marker.example",
        ] {
            assert_eq!(
                parse(key, raw).unwrap_err(),
                format!("{key} must be an HTTPS origin")
            );
        }
    }
}
