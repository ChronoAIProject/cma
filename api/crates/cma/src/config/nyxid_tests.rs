use crate::config::{
    test_fixture::{configured, TemporaryEntry, TEST_IMAGE},
    AuthMode, StartupConfig,
};

pub(super) const BASE: &str = "CHRONO_NYXID_BASE_URL";
pub(super) const PUBLIC: &str = "CHRONO_NYXID_PUBLIC_URL";
pub(super) const CLIENT: &str = "CHRONO_NYXID_CLIENT_ID";
pub(super) const SECRET: &str = "CHRONO_NYXID_CLIENT_SECRET";
pub(super) const SERVICE: &str = "CHRONO_NYXID_SERVICE_ID";
pub(super) const RESOURCE: &str = "CHRONO_NYXID_OAUTH_API_RESOURCE";
pub(super) const PROXY: &str = "CHRONO_NYXID_PROXY_ENABLED";
pub(super) const ISSUER: &str = "CHRONO_NYXID_PROXY_ISSUER";
pub(super) const JWKS: &str = "CHRONO_NYXID_PROXY_JWKS_URL";
pub(super) const AUDIENCE: &str = "CHRONO_NYXID_PROXY_AUDIENCE";
pub(super) const AUTH: &str = "CHRONO_AUTH_MODE";
pub(super) const PIN_ISSUER: &str = "CHRONO_SERVICE_AUTHORIZATION_ISSUER";
pub(super) const PIN_API: &str = "CHRONO_SERVICE_AUTHORIZATION_API_ORIGIN";
pub(super) const PINS_ENABLED: &str = "CHRONO_SERVICE_AUTHORIZATION_ENABLED";
const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const PART: &str = "CHRONO_FEATURE_SWITCHES_1";

pub(super) fn startup(
    backend_free: bool,
    proxy: bool,
    overrides: &[(&str, &str)],
    removed: Option<&str>,
) -> Result<StartupConfig, String> {
    let mut settings = vec![
        (AUTH, "provider"),
        (BASE, "https://identity.example"),
        (PUBLIC, "https://browser.example"),
        (CLIENT, "fixture-client"),
        (SECRET, "fixture-secret"),
    ];
    if proxy {
        settings.extend([
            (PROXY, "true"),
            (SERVICE, "cma-service"),
            (ISSUER, "https://issuer.example/tenant"),
            (JWKS, "http://127.0.0.1:12345/jwks"),
            (AUDIENCE, "urn:cma:proxy"),
        ]);
    }
    settings.extend_from_slice(overrides);
    settings.retain(|(key, _)| Some(*key) != removed);
    if !backend_free && removed != Some(AUTH) {
        return configured(&settings).map(|config| StartupConfig::Execution(Box::new(config)));
    }
    let secret = (!backend_free).then(|| TemporaryEntry::file(b"synthetic-sandbox-key"));
    if let Some(secret) = &secret {
        settings.extend([
            ("CHRONO_SANDBOX_BASE_URL", "http://sandbox.example"),
            ("CHRONO_SANDBOX_API_KEY_FILE", secret.path_str()),
            ("CHRONO_SANDBOX_IMAGE", TEST_IMAGE),
            ("CHRONO_SANDBOX_NAMESPACE", "fixture"),
            (
                "CHRONO_UPSTREAM_BASE_URL",
                "https://models.example/api/v1/proxy/s/model",
            ),
            ("CHRONO_UPSTREAM_WIRE_API", "responses"),
            ("CHRONO_PLATFORM_BASE_URL", "https://platform.example"),
        ]);
    }
    StartupConfig::from_lookup_with_names(
        |key| {
            assert!(
                !backend_free || !key.starts_with("CHRONO_SERVICE_AUTHORIZATION_"),
                "backend-free read service authorization: {key}"
            );
            Ok(settings
                .iter()
                .rev()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| *value)
                .or(match key {
                    "CHRONO_SANDBOX_PROVIDER" if backend_free => Some("none"),
                    "CHRONO_ENVIRONMENT" => Some("development"),
                    "CHRONO_MONGODB_URI" => Some("mongodb://localhost/cma"),
                    "CHRONO_DEPLOYMENT_ID" => Some("cma-test"),
                    "CHRONO_AUTH_ENCRYPTION_KEY" => {
                        Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
                    }
                    _ => None,
                })
                .map(str::to_owned))
        },
        settings.iter().map(|(key, _)| (*key).to_owned()),
    )
}

pub(super) fn field<'a>(config: &'a StartupConfig, key: &str) -> Option<&'a str> {
    let (auth, browser, service, resource, issuer, jwks, audience) = match config {
        StartupConfig::Execution(c) => (
            &c.auth_mode,
            &c.nyxid_public_url,
            &c.nyxid_service_id,
            &c.nyxid_oauth_api_resource,
            &c.nyxid_proxy_issuer,
            &c.nyxid_proxy_jwks_url,
            &c.nyxid_proxy_audience,
        ),
        StartupConfig::BackendFree(c) => (
            &c.authentication.auth_mode,
            &c.authentication.nyxid_public_url,
            &c.nyxid_service_id,
            &c.nyxid_oauth_api_resource,
            &c.nyxid_proxy_issuer,
            &c.nyxid_proxy_jwks_url,
            &c.nyxid_proxy_audience,
        ),
    };
    if let AuthMode::Provider {
        base_url,
        client_id,
        client_secret,
        ..
    } = auth
    {
        match key {
            BASE => return Some(base_url),
            CLIENT => return Some(client_id),
            SECRET => return Some(client_secret),
            _ => {}
        }
    }
    match key {
        PUBLIC => browser.as_deref(),
        SERVICE => service.as_deref(),
        RESOURCE => resource.as_deref(),
        ISSUER => issuer.as_deref(),
        JWKS => jwks.as_deref(),
        AUDIENCE => audience.as_deref(),
        _ => None,
    }
}

fn rejection(mode: bool, proxy: bool, key: &str, raw: &str) -> String {
    let error = startup(mode, proxy, &[(key, raw)], None)
        .err()
        .unwrap_or_else(|| panic!("accepted {key} case {raw:?}"));
    assert!(error.contains(key), "{error}");
    error
}

macro_rules! both_modes {
    ($($name:ident($mode:ident) $body:block)*) => {
        mod execution {
            use super::*;
            $(#[test] fn $name() { let $mode = false; $body })*
        }
        mod backend_free {
            use super::*;
            $(#[test] fn $name() { let $mode = true; $body })*
        }
    };
}

both_modes! {
    t4_rejects_normalized_base_spelling(mode) {
        for raw in [
            "https://iden\ttity.example", "https://iden\ntity.example",
            " https://identity.example", "https://identity.example ",
            "https:/identity.example", "https:identity.example",
            "https://@identity.example", "https:\\identity.example",
            "https://identity.example\\", "https://identity.example\u{a0}",
            "https://identity.example\u{7f}", "https://identity.example\0",
        ] {
            rejection(mode, false, BASE, raw);
        }
    }
    t4_rejects_client_id_padding(mode) {
        for raw in [
            " padded",
            "padded ",
            "a\nb",
            "a\tb",
            "\u{a0}id",
            "id\u{2003}",
            "a\0b",
            "a\u{7f}b",
        ] {
            rejection(mode, false, CLIENT, raw);
        }
    }
    t4_rejects_supplied_service_id(mode) {
        for raw in [
            "two words",
            " padded",
            "padded ",
            "a\nb",
            "a\tb",
            "a\u{a0}b",
            "a\0b",
            "a\u{7f}b",
            &"a".repeat(257),
            &"é".repeat(129),
        ] {
            for proxy in [false, true] {
                rejection(mode, proxy, SERVICE, raw);
            }
        }
    }
    t4_requires_active_proxy_fields_early(mode) {
        for key in [JWKS, ISSUER, SERVICE] {
            let error = startup(mode, true, &[], Some(key)).err().expect("missing proxy field accepted");
            assert_eq!(error, format!("{key} is required"));
            for raw in ["", " ", "\t\n", "\u{a0}\u{2003}"] {
                assert_eq!(rejection(mode, true, key, raw), format!("{key} is required"));
            }
        }
    }
    t4_requires_provider_for_proxy(mode) {
        let error = startup(mode, true, &[(AUTH, "trusted")], None).err().expect("trusted proxy accepted");
        assert_eq!(error, "NyxID proxy authentication requires provider auth");
    }
    t4_rejects_active_proxy_endpoint_shape(mode) {
        for key in [ISSUER, JWKS] {
            for raw in [
                "/relative", "ftp://issuer.example", "https://", "https:///",
                "https://issuer.example:bad", "https://issuer.example:65536",
                "http://issuer.example/path", "http://192.0.2.1/path", "http://0.0.0.0",
                "http://[::]", "http://localhost.evil.example", "http://localhost.example",
                "https://user@issuer.example", "https://user:password@issuer.example",
                "https://issuer.example?", "https://issuer.example#",
            ] {
                rejection(mode, true, key, raw);
            }
        }
    }
    t4_rejects_proxy_endpoint_normalization(mode) {
        for key in [ISSUER, JWKS] {
            for raw in [
                "https://iss\tuer.example", "https://iss\nuer.example", "https://iss\ruer.example",
                " https://issuer.example", "https://issuer.example ",
                "https://issuer.example/\u{a0}", "https://issuer.example/\u{7f}",
                "https://issuer.example/\0", "https://issuer.example\\path",
                "https:\\issuer.example", "https://@issuer.example",
                "https:/issuer.example", "https:issuer.example", "https:///issuer.example",
            ] {
                rejection(mode, true, key, raw);
            }
        }
    }
    t4_rejects_active_proxy_audience(mode) {
        for raw in [
            " padded",
            "padded ",
            "",
            " ",
            "\u{a0}",
            "\u{2003}id",
            "id\u{a0}",
            "a\nb",
            "a\tb",
            "a\0b",
            "a\u{7f}b",
            &"a".repeat(2049),
            &"é".repeat(1025),
        ] {
            rejection(mode, true, AUDIENCE, raw);
        }
    }
    t4_rejects_resource_spelling(mode) {
        for auth in ["provider", "trusted"] {
            for raw in [
                " https://api.example/path", "https://api.example/path ",
                "https://a\tpi.example/path", "https://a\npi.example/path",
                "https://api.example\\path", "https://@api.example/path",
                "https:/api.example/path", "https:api.example/path",
                "https:///api.example/path", "https://api.example/path\u{7f}",
                "https://api.example/path\u{a0}",
            ] {
                let error = startup(mode, false, &[(AUTH, auth), (RESOURCE, raw)], None)
                    .err().expect("resource spelling accepted");
                assert!(error.contains(RESOURCE), "{error}");
            }
        }
    }
    t4_rejects_effective_bundled_proxy(mode) {
        let enabled = format!("{PROXY}=true");
        let disabled = format!("{PROXY}=false");
        for source in [BUNDLE, PART] {
            for key in [SERVICE, ISSUER, JWKS] {
                let mut values = vec![(source, enabled.as_str())];
                values.extend([
                    (SERVICE, "cma-service"),
                    (ISSUER, "https://issuer.example"),
                    (JWKS, "https://issuer.example/jwks"),
                ]);
                let error = startup(mode, false, &values, Some(key)).err().expect("bundled proxy bypassed validation");
                assert_eq!(error, format!("{key} is required"));
            }
        }
        assert!(startup(mode, false, &[(BUNDLE, &enabled), (PROXY, "false")], None).is_ok());
        let error = startup(mode, false, &[(BUNDLE, &disabled), (PROXY, "true")], None)
            .err().expect("standalone proxy bypassed validation");
        assert_eq!(error, format!("{SERVICE} is required"));
    }
    t4_errors_do_not_echo_values(mode) {
        for (key, raw) in [
            (BASE, "https://base-marker.example\t"), (CLIENT, " client-marker"),
            (SERVICE, "service marker"), (RESOURCE, "https://resource-marker.example\t"),
            (ISSUER, "https://issuer-marker.example?"), (JWKS, "https://jwks-marker.example#"),
            (AUDIENCE, " audience-marker"),
        ] {
            let error = startup(mode, true, &[(key, raw), (SECRET, "secret-marker")], None)
                .err().expect("invalid marker accepted");
            assert!(error.starts_with(key), "{error}");
            for marker in [
                raw,
                "base-marker",
                "client-marker",
                "service marker",
                "resource-marker",
                "issuer-marker",
                "jwks-marker",
                "audience-marker",
                "secret-marker",
                "fixture-client",
                "fixture-secret",
            ] {
                assert!(!error.contains(marker), "value leaked in {error}");
            }
        }
    }
    t4_requires_sanitized_deployment_bindings(mode) {
        for resource in ["https://api.example", "https://api.example/resource", ""] {
            for key in [CLIENT, SECRET, SERVICE] {
                let error = startup(mode, true, &[(RESOURCE, resource)], Some(key))
                    .err().expect("required deployment binding accepted");
                assert_eq!(error, format!("{key} is required"));
            }
        }
    }
    t4_preserves_required_provider_fields(mode) {
        for key in [BASE, PUBLIC, CLIENT, SECRET] {
            let error = startup(mode, false, &[], Some(key)).err().expect("required field accepted");
            assert_eq!(error, format!("{key} is required"));
            for raw in ["", " ", "\t\n", "\u{a0}"] {
                assert_eq!(rejection(mode, false, key, raw), format!("{key} is required"));
            }
        }
    }
    t4_preserves_existing_url_rejections(mode) {
        for raw in [
            "ftp://identity.example",
            "https://",
            "https://identity.example/path",
            "https://identity.example?",
            "https://identity.example#",
            "https://user@identity.example",
            "https://identity.example:65536",
        ] {
            rejection(mode, false, BASE, raw);
        }
        for raw in [
            "http://localhost:8080",
            "HTTPS://browser.example",
            "https://BROWSER.EXAMPLE",
            "https://browser.example:443",
            "https://browser.example/",
            "https://browser.example/path",
            &format!("https://{}.example",
            "a".repeat(2048)),
        ] {
            rejection(mode, false, PUBLIC, raw);
        }
        for auth in ["provider", "trusted"] {
            for raw in [
                "http://[::1]/path",
                "http://127.23.4.5/path",
                "http://api.example/path",
                "https://user@api.example",
                "https://api.example?",
                "https://api.example#",
                "https://",
                "/relative",
            ] {
                assert!(startup(mode, false, &[(AUTH, auth), (RESOURCE, raw)], None).is_err());
            }
        }
    }
}

#[test]
fn t4_preserves_service_authorization_switch_and_pins() {
    for auth in ["provider", "trusted"] {
        for enabled in [None, Some("false")] {
            for pins in [
                vec![],
                vec![
                    (PIN_ISSUER, " invalid issuer"),
                    (PIN_API, "https://@api.example"),
                ],
            ] {
                let mut settings = vec![(AUTH, auth)];
                settings.extend(enabled.map(|value| (PINS_ENABLED, value)));
                settings.extend(pins);
                let StartupConfig::Execution(c) = startup(false, false, &settings, None).unwrap()
                else {
                    panic!("expected execution");
                };
                assert!(!c.features.service_authorization);
                assert!(c.service_authorization.is_none());
            }
        }
        let settings = [
            (AUTH, auth),
            (PINS_ENABLED, "true"),
            (PIN_ISSUER, "https://issuer.example"),
            (PIN_API, "https://api.example"),
        ];
        for key in [PIN_ISSUER, PIN_API] {
            let error = startup(false, false, &settings, Some(key)).err().unwrap();
            assert_eq!(
                error,
                format!("{key} is required when service authorization is enabled")
            );
            for raw in [
                " https://issuer.example",
                "https://@issuer.example",
                "https:/issuer.example",
                "https://iss\tuer.example",
                "https://issuer.example\\",
                "",
            ] {
                let mut values = settings.to_vec();
                values.push((key, raw));
                assert_eq!(
                    startup(false, false, &values, None).err().unwrap(),
                    format!("{key} must be an HTTPS origin")
                );
            }
            for raw in [
                "https://issuer.example/",
                "HTTPS://ISSUER.EXAMPLE",
                "https://issuer.example:443",
            ] {
                let mut values = settings.to_vec();
                values.push((key, raw));
                let config = startup(false, false, &values, None).unwrap();
                let StartupConfig::Execution(c) = config else {
                    panic!("expected execution")
                };
                assert!(c.features.service_authorization);
                let pins = c.service_authorization.unwrap();
                assert_eq!(
                    if key == PIN_ISSUER {
                        pins.issuer
                    } else {
                        pins.api_origin
                    }
                    .as_str(),
                    "https://issuer.example/"
                );
            }
        }
        for enabled in [None, Some("false"), Some("true"), Some("invalid")] {
            for pins in [
                vec![],
                vec![
                    (PIN_ISSUER, " invalid issuer"),
                    (PIN_API, "https://@api.example"),
                ],
            ] {
                let mut values = vec![(AUTH, auth)];
                values.extend(enabled.map(|value| (PINS_ENABLED, value)));
                values.extend(pins);
                assert!(matches!(
                    startup(true, false, &values, None).unwrap(),
                    StartupConfig::BackendFree(_)
                ));
            }
        }
    }
}
