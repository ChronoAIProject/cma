#[test]
fn metadata_token_policy_preserves_size_lease_and_header_edges() {
    use cma_sandbox_adapter::connection::{
        metadata_chunk_fits, metadata_reply_allowed, metadata_token_allowed,
    };

    assert!(metadata_reply_allowed(200, Some("Google"), None));
    assert!(metadata_reply_allowed(299, Some("Google"), Some(65_536)));
    assert!(!metadata_reply_allowed(199, Some("Google"), None));
    assert!(!metadata_reply_allowed(300, Some("Google"), None));
    assert!(!metadata_reply_allowed(200, Some("google"), None));
    assert!(!metadata_reply_allowed(200, Some("Google"), Some(65_537)));
    assert!(metadata_chunk_fits(65_535, 1));
    assert!(!metadata_chunk_fits(65_536, 1));
    assert!(!metadata_chunk_fits(usize::MAX, 1));
    assert!(metadata_token_allowed("Bearer", 61, &[b'x'; 16_384]));
    assert!(metadata_token_allowed("Bearer", 86_400, b"x"));
    assert!(!metadata_token_allowed("Bearer", 61, &[b'x'; 16_385]));
    assert!(!metadata_token_allowed("Bearer", 61, b""));
    assert!(!metadata_token_allowed("Bearer", 60, b"x"));
    assert!(!metadata_token_allowed("Bearer", 86_401, b"x"));
    assert!(!metadata_token_allowed("bearer", 61, b"x"));

    for byte in u8::MIN..=u8::MAX {
        assert_eq!(
            metadata_token_allowed("Bearer", 61, &[byte]),
            !byte.is_ascii_whitespace() && !byte.is_ascii_control()
        );
    }
}

#[test]
fn metadata_authority_preserves_uri_and_host_comparison() {
    use cma_sandbox_adapter::connection::{
        metadata_ascii_fold, metadata_component_matches, metadata_target_allowed,
    };

    for byte in u8::MIN..=u8::MAX {
        assert_eq!(metadata_ascii_fold(byte), byte.to_ascii_lowercase());
    }
    assert!(metadata_component_matches(
        Some(b"EXAMPLE"),
        Some(b"example"),
        true
    ));
    assert!(!metadata_component_matches(
        Some(b"EXAMPLE"),
        Some(b"example"),
        false
    ));
    assert!(!metadata_component_matches(
        Some(b"example"),
        Some(b"example:443"),
        true
    ));
    assert!(!metadata_component_matches(Some(b"example"), None, true));
    assert!(metadata_component_matches(None, None, false));

    let target: http::Uri = "https://native-api.example:443".parse().unwrap();
    let authority = target
        .authority()
        .map(|authority| authority.as_str().as_bytes());
    let scheme = target.scheme_str().map(str::as_bytes);
    for (request, host, allowed) in [
        ("/", None, true),
        (
            "HTTPS://NATIVE-API.EXAMPLE:443/",
            Some(&b"native-api.example:443"[..]),
            true,
        ),
        (
            "https://native-api.example:443/",
            Some(&b"NATIVE-API.EXAMPLE:443"[..]),
            false,
        ),
        ("https://native-api.example/", None, false),
        ("https://native-api.example:444/", None, false),
        ("http://native-api.example:443/", None, false),
    ] {
        let request: http::Uri = request.parse().unwrap();
        let original_allowed = request
            .authority()
            .is_none_or(|value| Some(value) == target.authority())
            && request
                .scheme()
                .is_none_or(|value| Some(value) == target.scheme())
            && host.is_none_or(|value| authority == Some(value));
        let checked = metadata_target_allowed(
            request.authority().map(|value| value.as_str().as_bytes()),
            request.scheme_str().map(str::as_bytes),
            host,
            authority,
            scheme,
        );
        assert_eq!(checked, original_allowed);
        assert_eq!(checked, allowed);
    }
}

#[tokio::test(start_paused = true)]
async fn native_discovery_repeats_only_unanswered_reads() {
    use cma_sandbox_adapter::connection::{next_discovery_attempt, read_discovery};
    use std::{cell::Cell, future::pending, time::Duration};
    use tokio::time::Instant;

    assert_eq!(next_discovery_attempt(0), None);
    assert_eq!(next_discovery_attempt(1), Some(2));
    assert_eq!(next_discovery_attempt(4), Some(5));
    assert_eq!(next_discovery_attempt(5), None);
    assert_eq!(next_discovery_attempt(u32::MAX), None);

    let calls = Cell::new(0);
    let started = Instant::now();
    let unanswered = read_discovery("fixture", || {
        calls.set(calls.get() + 1);
        pending::<kube::Result<()>>()
    })
    .await;
    assert!(unanswered.is_none());
    assert_eq!(calls.get(), 5);
    assert_eq!(started.elapsed(), Duration::from_secs(10));

    calls.set(0);
    let started = Instant::now();
    let answered = read_discovery("fixture", || {
        calls.set(calls.get() + 1);
        let attempt = calls.get();
        async move {
            if attempt == 1 {
                pending::<kube::Result<()>>().await
            } else {
                Err(kube::Error::LinesCodecMaxLineLengthExceeded)
            }
        }
    })
    .await;
    assert!(matches!(
        answered,
        Some(Err(kube::Error::LinesCodecMaxLineLengthExceeded))
    ));
    assert_eq!(calls.get(), 2);
    assert_eq!(started.elapsed(), Duration::from_secs(2));
}

#[test]
fn metadata_token_expires_at_the_refresh_deadline() {
    use cma_sandbox_adapter::connection::{metadata_refresh_delay, metadata_token_is_fresh};
    use std::cmp::Ordering::{Equal, Greater, Less};

    assert!(metadata_token_is_fresh(Less));
    assert!(!metadata_token_is_fresh(Equal));
    assert!(!metadata_token_is_fresh(Greater));
    assert_eq!(metadata_refresh_delay(0), None);
    assert_eq!(metadata_refresh_delay(60), None);
    assert_eq!(metadata_refresh_delay(61), Some(1));
    assert_eq!(metadata_refresh_delay(86_400), Some(86_340));
    assert_eq!(metadata_refresh_delay(86_401), None);
    assert_eq!(metadata_refresh_delay(u64::MAX), None);
}

#[test]
fn remote_configuration_preserves_origin_and_unicode_path_edges() {
    use cma_sandbox_adapter::connection::config_policy::{
        remote_canonical_origin, remote_credential_text_allowed, remote_origin_fields_allowed,
        RemoteOriginFields,
    };
    use cma_sandbox_adapter::connection::{RemoteKubernetesAuth, RemoteKubernetesConfig};

    let config = RemoteKubernetesConfig {
        server: "https://native-api.example".to_owned(),
        ca_file: "/fixture/ca.crt".to_owned(),
        auth: RemoteKubernetesAuth::GoogleMetadata,
    };
    assert!(config.validate().is_ok());
    for server in [
        "https://native-api.example/",
        "https://native-api.example?",
        "https://native-api.example#",
        "https://user@native-api.example",
        "https://NATIVE-API.example",
    ] {
        assert!(RemoteKubernetesConfig {
            server: server.into(),
            ..config.clone()
        }
        .validate()
        .is_err());
    }
    let fields = || RemoteOriginFields {
        scheme: "https",
        host: Some("native-api.example"),
        username: "",
        password: None,
        path: "/",
        query: None,
        fragment: None,
    };
    assert!(remote_origin_fields_allowed(2_048, fields()));
    assert!(!remote_origin_fields_allowed(2_049, fields()));
    assert!(!remote_origin_fields_allowed(
        2_048,
        RemoteOriginFields {
            host: None,
            ..fields()
        }
    ));
    assert!(remote_canonical_origin(&config.server, &config.server));
    assert!(!remote_canonical_origin(
        "https://native-api.example/",
        &config.server
    ));
    assert!(remote_credential_text_allowed(&[b'x'; 4_096]));
    assert!(!remote_credential_text_allowed(&[b'x'; 4_097]));
    assert!(remote_credential_text_allowed(&[0xc2, 0xa0]));
    assert!(!remote_credential_text_allowed(&[0xc2, 0x9f]));
    for scalar in (0..=0x10ffff).filter_map(char::from_u32) {
        let mut utf8 = [0; 4];
        let encoded = scalar.encode_utf8(&mut utf8);
        assert_eq!(
            remote_credential_text_allowed(encoded.as_bytes()),
            !scalar.is_control()
        );
    }
}

#[test]
fn remote_authentication_mode_keeps_absent_and_file_on_standard_transport() {
    use cma_sandbox_adapter::connection::config_policy::remote_uses_metadata;

    assert!(!remote_uses_metadata(None));
    assert!(!remote_uses_metadata(Some(false)));
    assert!(remote_uses_metadata(Some(true)));
}
