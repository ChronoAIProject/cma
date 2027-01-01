use cma_sandbox_domain::credential::{
    InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialAuthority,
    SandboxCredentialSource, ServiceConnectionSelection,
};
use cma_types::ServiceId;

#[test]
fn launch_credential_source_is_exact() {
    let managed = SandboxCredentialSource::Managed;
    assert!(managed.is_managed());
    assert!(managed.validate());
    for (digest, expected) in [
        ("a".repeat(64), true),
        ("A".repeat(64), false),
        ("a".repeat(63), false),
        ("g".repeat(64), false),
    ] {
        let source = SandboxCredentialSource::Provided { key_sha256: digest };
        assert!(!source.is_managed());
        assert_eq!(source.validate(), expected);
    }
    for (id, endpoint, expected) in [
        ("bind", None, true),
        ("bind", Some("host"), true),
        ("", None, false),
        ("bind", Some("bad host"), false),
    ] {
        let source = SandboxCredentialSource::Binding {
            binding_id: id.into(),
            tool_endpoint: endpoint.map(str::to_owned),
        };
        assert_eq!(source.validate(), expected);
    }
}

#[test]
fn launch_credential_receipt_matches_source() {
    let supplied = SandboxCredentialSource::Provided { key_sha256: "a".repeat(64) };
    let binding = SandboxCredentialSource::Binding {
        binding_id: "bind".into(),
        tool_endpoint: None,
    };
    let mut authority = SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: format!("provided-{}", "a".repeat(64)),
        provider_state_version: 1,
        issued_at: "2026-11-16T00:00:00Z".into(),
        expires_at: String::new(),
        grant_fingerprint: "fixture".into(),
    };
    assert!(supplied.accepts(&authority));
    assert!(binding.accepts(&authority));
    authority.provider_state_version = 2;
    assert!(!supplied.accepts(&authority));
    assert!(!binding.accepts(&authority));
    authority.provider_state_version = 1;
    authority.provider_key_id = format!("provided-{}", "b".repeat(64));
    assert!(!supplied.accepts(&authority));
    assert!(binding.accepts(&authority));
    authority.provider_key_id.replace_range(0..1, "P");
    assert!(!binding.accepts(&authority));
    authority.provider_key_id = format!("provided-{}", "A".repeat(64));
    assert!(!binding.accepts(&authority));
    authority.provider_key_id = format!("provided-{}", "a".repeat(64));
    authority.expires_at = "2026-11-16T00:00:01Z".into();
    assert!(!binding.accepts(&authority));
    assert!(!supplied.accepts(&authority));
    assert!(SandboxCredentialSource::Managed.accepts(&authority));
}

#[test]
fn default_omission_and_retained_connection_follow_the_source() {
    let default = SandboxCredentialSource::Managed;
    assert!(default.is_default_managed());
    assert!(default.initial_connection().is_none());

    let connected = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: ServiceId::new("fixture-service"),
                connection_id: "fixture-connection".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "fixture/repository".into(),
        },
    };
    let SandboxCredentialSource::ManagedConnection { initial } = &connected else {
        unreachable!();
    };
    assert!(connected.is_managed());
    assert!(!connected.is_default_managed());
    assert!(std::ptr::eq(connected.initial_connection().unwrap(), initial));
    for source in [
        SandboxCredentialSource::Provided { key_sha256: String::new() },
        SandboxCredentialSource::Binding { binding_id: String::new(), tool_endpoint: None },
    ] {
        assert!(!source.is_default_managed());
        assert!(source.initial_connection().is_none());
    }
}
