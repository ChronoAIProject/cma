use super::nyxid_tests::*;
use crate::config::{AuthMode, StartupConfig};

fn preserves(mode: bool, proxy: bool, key: &str, raw: &str) {
    let config = startup(mode, proxy, &[(key, raw)], None).unwrap();
    assert_eq!(field(&config, key), Some(raw));
}

#[test]
fn t4_preserves_base_transport_and_shape() {
    for mode in [false, true] {
        for raw in [
            "http://identity:8080",
            "http://localhost:8080",
            "http://127.23.4.5:8080",
            "http://[::1]:8080",
            "http://0.0.0.0:8080",
            "https://identity.example",
            "https://identity.example/",
            "HTTPS://IDENTITY.EXAMPLE:443",
        ] {
            preserves(mode, false, BASE, raw);
        }
        preserves(mode, false, PUBLIC, "https://browser.example");
    }
}

#[test]
fn t4_preserves_optional_fields_and_startup_variants() {
    for mode in [false, true] {
        let config = startup(mode, false, &[], None).unwrap();
        assert_eq!(matches!(config, StartupConfig::BackendFree(_)), mode);
        for key in [SERVICE, RESOURCE, ISSUER, JWKS, AUDIENCE] {
            assert_eq!(field(&config, key), None);
        }
        for raw in ["", " \t\n", "\u{a0}"] {
            assert_eq!(
                field(
                    &startup(mode, false, &[(SERVICE, raw)], None).unwrap(),
                    SERVICE
                ),
                None
            );
        }
        assert_eq!(
            field(
                &startup(mode, false, &[(RESOURCE, "")], None).unwrap(),
                RESOURCE
            ),
            None
        );
        let config = startup(
            mode,
            false,
            &[
                (AUTH, "trusted"),
                (BASE, "invalid"),
                (PUBLIC, "invalid"),
                (CLIENT, " padded"),
                (SECRET, ""),
                (SERVICE, "invalid service"),
            ],
            None,
        )
        .unwrap();
        let auth = match &config {
            StartupConfig::Execution(c) => &c.auth_mode,
            StartupConfig::BackendFree(c) => &c.authentication.auth_mode,
        };
        assert!(matches!(auth, AuthMode::Trusted { .. }));
        assert_eq!(field(&config, PUBLIC), None);
    }
}

#[test]
fn t4_preserves_disabled_proxy_and_independent_flags() {
    let proof = "CHRONO_NYXID_PROXY_REQUIRE_REQUEST_PROOF";
    let resource = "CHRONO_NYXID_RESOURCE_REQUEST_ENABLED";
    let replay = "CHRONO_NYXID_PROXY_REPLAY_PRINCIPAL_ENABLED";
    for mode in [false, true] {
        for auth in ["trusted", "provider"] {
            for flag in [proof, resource, replay] {
                let config = startup(
                    mode,
                    false,
                    &[
                        (AUTH, auth),
                        (PROXY, "false"),
                        (ISSUER, " invalid issuer"),
                        (JWKS, "invalid\\jwks"),
                        (AUDIENCE, " invalid\naudience"),
                        (flag, "true"),
                    ],
                    None,
                )
                .unwrap();
                assert_eq!(field(&config, ISSUER), Some(" invalid issuer"));
                assert_eq!(field(&config, JWKS), Some("invalid\\jwks"));
                assert_eq!(field(&config, AUDIENCE), Some(" invalid\naudience"));
                match config {
                    StartupConfig::Execution(c) => {
                        assert!(!c.features.nyxid_proxy);
                        assert_eq!(c.features.nyxid_proxy_require_request_proof, flag == proof);
                        assert_eq!(c.features.nyxid_resource_request, flag == resource);
                        assert_eq!(c.features.nyxid_proxy_replay_principal, flag == replay);
                    }
                    StartupConfig::BackendFree(c) => {
                        assert!(!c.nyxid_proxy);
                        assert_eq!(c.nyxid_proxy_require_request_proof, flag == proof);
                        assert_eq!(c.nyxid_resource_request, flag == resource);
                    }
                }
            }
        }
    }
}

#[test]
fn t4_preserves_resource_transport() {
    for mode in [false, true] {
        for auth in ["provider", "trusted"] {
            for raw in [
                "http://localhost:8080/api",
                "http://127.0.0.1:8080/api",
                "https://api.example/resource",
                "HTTPS://API.EXAMPLE:443/a%2Fb",
            ] {
                let config = startup(mode, false, &[(AUTH, auth), (RESOURCE, raw)], None).unwrap();
                assert_eq!(field(&config, RESOURCE), Some(raw));
            }
        }
    }
}

#[test]
fn t4_preserves_proxy_loopback() {
    for mode in [false, true] {
        for key in [ISSUER, JWKS] {
            for raw in [
                "http://localhost:12345/tenant",
                "http://127.0.0.1:12345/jwks",
                "http://127.23.4.5:12345/tenant",
                "http://[::1]:12345/jwks",
                "http://127.1:12345/jwks",
                "http://2130706433:12345/jwks",
                "http://[0:0:0:0:0:0:0:1]:12345/jwks",
                "HTTPS://ISSUER.EXAMPLE:443/a%2Fb",
                "https://issuer.example/tenant",
            ] {
                preserves(mode, true, key, raw);
            }
        }
    }
}

#[test]
fn t4_preserves_distinct_hosts_and_audiences() {
    for mode in [false, true] {
        let settings = [
            (BASE, "https://identity.example"),
            (PUBLIC, "https://browser.example"),
            (ISSUER, "https://issuer.example/tenant"),
            (JWKS, "https://keys.example/jwks"),
            (RESOURCE, "https://api.example/resource"),
            ("CHRONO_SERVER_PUBLIC_URL", "https://app.example/"),
        ];
        for raw in [
            "urn:cma:proxy",
            "https://bot.example/proxy/path",
            "opaque audience",
            "opaque\u{a0}audience",
        ] {
            let mut values = settings.to_vec();
            values.push((AUDIENCE, raw));
            let config = startup(mode, true, &values, None).unwrap();
            assert_eq!(field(&config, AUDIENCE), Some(raw));
            for (key, value) in &settings[..5] {
                assert_eq!(field(&config, key), Some(*value));
            }
        }
        let config = startup(mode, true, &settings, Some(AUDIENCE)).unwrap();
        assert_eq!(field(&config, AUDIENCE), None);
        let public_url = match &config {
            StartupConfig::Execution(c) => &c.public_url,
            StartupConfig::BackendFree(c) => &c.server.public_url,
        };
        assert_eq!(public_url, "https://app.example/");
    }
}

#[test]
fn t4_preserves_opaque_values() {
    for mode in [false, true] {
        for raw in [
            "cma-service",
            "123e4567-e89b-12d3-a456-426614174000",
            &"a".repeat(256),
            &"é".repeat(128),
        ] {
            preserves(mode, true, SERVICE, raw);
        }
        for raw in [&"a".repeat(2048), &"é".repeat(1024)] {
            preserves(mode, true, AUDIENCE, raw);
        }
        for raw in ["client name", "client\u{a0}name"] {
            preserves(mode, false, CLIENT, raw);
        }
        for raw in [" opaque secret ", "\topaque\nsecret\t", &"s".repeat(8193)] {
            preserves(mode, false, SECRET, raw);
        }
    }
}

#[test]
fn t4_preserves_bundle_defaults_and_valid_active_proxy() {
    for mode in [false, true] {
        for (key, value) in [
            ("CHRONO_FEATURE_SWITCHES", ""),
            ("CHRONO_FEATURE_SWITCHES", "CHRONO_NYXID_PROXY_ENABLED=true"),
            (
                "CHRONO_FEATURE_SWITCHES_1",
                "CHRONO_NYXID_PROXY_ENABLED=true",
            ),
        ] {
            let config = startup(
                mode,
                false,
                &[
                    (SERVICE, "cma-service"),
                    (ISSUER, "https://issuer.example/tenant"),
                    (JWKS, "http://127.0.0.1:12345/jwks"),
                    (key, value),
                ],
                None,
            )
            .unwrap();
            let enabled = match config {
                StartupConfig::Execution(c) => c.features.nyxid_proxy,
                StartupConfig::BackendFree(c) => c.nyxid_proxy,
            };
            assert_eq!(enabled, !value.is_empty());
        }
    }
}

#[test]
fn t4_sanitized_deployment_and_dev_generator_shapes() {
    let projections = [
        (
            "staging-like",
            true,
            vec![
                (AUTH, "provider"),
                (PINS_ENABLED, "true"),
                (PIN_ISSUER, "https://issuer.example"),
                (PIN_API, "https://api.example"),
                (RESOURCE, "https://api.example"),
                (AUDIENCE, "https://app.example"),
            ],
        ),
        (
            "prod-like",
            true,
            vec![
                (RESOURCE, "https://api.example/resource"),
                (AUDIENCE, "https://bot.example/proxy"),
            ],
        ),
        (
            "legacy-k8s",
            true,
            vec![
                (AUTH, "provider"),
                (RESOURCE, ""),
                (AUDIENCE, "https://app.example"),
            ],
        ),
        (
            "migration-generator",
            false,
            vec![(BASE, "http://identity:8080"), (PROXY, "false")],
        ),
        (
            "native-generator",
            false,
            vec![(BASE, "http://identity:8080"), (PROXY, "false")],
        ),
    ];
    for mode in [false, true] {
        for (name, proxy, values) in &projections {
            let mut settings = values.clone();
            settings.extend([
                (JWKS, "https://keys.example/.well-known/jwks.json"),
                ("CHRONO_SERVER_PUBLIC_URL", "https://app.example"),
            ]);
            let removed = (*name == "prod-like").then_some(AUTH);
            let config = startup(mode, *proxy, &settings, removed)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(
                field(&config, BASE),
                Some(if *proxy {
                    "https://identity.example"
                } else {
                    "http://identity:8080"
                })
            );
            assert_eq!(field(&config, PUBLIC), Some("https://browser.example"));
            for (key, value) in &settings {
                if matches!(*key, RESOURCE | ISSUER | JWKS | AUDIENCE) {
                    assert_eq!(field(&config, key), (!value.is_empty()).then_some(*value));
                }
            }
            match config {
                StartupConfig::Execution(c) => {
                    assert_eq!(c.features.nyxid_proxy, *proxy);
                    assert_eq!(c.public_url, "https://app.example");
                    assert_eq!(c.features.service_authorization, *name == "staging-like");
                    assert_eq!(c.service_authorization.is_some(), *name == "staging-like");
                }
                StartupConfig::BackendFree(c) => {
                    assert_eq!(c.nyxid_proxy, *proxy);
                    assert_eq!(c.server.public_url, "https://app.example");
                }
            }
            for key in [CLIENT, SECRET] {
                assert_eq!(
                    startup(mode, *proxy, &settings, Some(key)).err().unwrap(),
                    format!("{key} is required")
                );
            }
        }
    }
}
