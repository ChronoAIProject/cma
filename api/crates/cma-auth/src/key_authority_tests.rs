//! Compare the actual Manager projections with the original Layer 2 decisions.
use crate::sandbox::{credential_key_scope, material_authority};
use layer2_core::sandbox::{
    command_test_support::{sandbox, NOW},
    InitialServiceConnection, RepositoryCredentialRequirement, RuntimeBinding,
    SandboxCredentialAuthority, SandboxCredentialSource as Source, SandboxServiceGrant,
    SandboxServiceScopeRevision, ServiceConnectionSelection,
};
use layer2_core::ServiceId;

fn selected(service: &str, id: &str) -> ServiceConnectionSelection {
    ServiceConnectionSelection {
        service: ServiceId::new(service),
        connection_id: id.to_owned(),
    }
}

fn initial(selection: ServiceConnectionSelection) -> Source {
    Source::ManagedConnection {
        initial: InitialServiceConnection {
            selection,
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "owner/name".into(),
        },
    }
}

#[test]
fn authority_agrees_with_layer_two() {
    let good = "a0".repeat(32);
    let different = "f".repeat(64);
    let mut sources = vec![Source::Managed, initial(selected("api-github", "first"))];
    for id in [
        "key_1-".to_owned(),
        String::new(),
        "a".repeat(128),
        "a".repeat(129),
        "a.b".into(),
        "é".into(),
    ] {
        for tool_endpoint in [
            None,
            Some("https://example.test".into()),
            Some(String::new()),
            Some("a".repeat(4096)),
            Some("a".repeat(4097)),
            Some("é".repeat(2048)),
            Some(format!("{}a", "é".repeat(2048))),
            Some("a\u{2002}b".into()),
            Some("a\u{7f}b".into()),
        ] {
            sources.push(Source::Binding {
                binding_id: id.clone(),
                tool_endpoint,
            });
        }
    }
    let mut ids = vec![
        String::new(),
        good.clone(),
        format!("Provided-{good}"),
        format!("provided-{good}x"),
    ];
    for hash in [
        good,
        different,
        "C".repeat(64),
        "g".repeat(64),
        "1".repeat(63),
        "2".repeat(65),
        "é".repeat(32),
    ] {
        ids.push(format!("provided-{hash}"));
        sources.push(Source::Provided { key_sha256: hash });
    }
    for source in &sources {
        for id in &ids {
            for version in [-1, 0, 1, 2] {
                for expiry in ["", " ", "2026-10-05T00:00:00Z"] {
                    let authority = SandboxCredentialAuthority {
                        generation: 1,
                        provider_key_id: id.clone(),
                        provider_state_version: version,
                        issued_at: NOW.into(),
                        expires_at: expiry.into(),
                        grant_fingerprint: "0".repeat(64),
                    };
                    assert_eq!(
                        material_authority(source, &authority).is_some(),
                        source.accepts(&authority),
                        "{source:?} {id} version {version} expiry {expiry:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn key_scope_agrees_with_layer_two_on_every_revision_and_connection() {
    let names = |items: &[&str]| items.iter().map(|s| ServiceId::new(*s)).collect::<Vec<_>>();
    let choices = [
        None,
        Some(selected("git", "old")),
        Some(selected("git", "new")),
        Some(selected("model", "old")),
    ];
    for original in &choices {
        let mut parent = sandbox("s", "owner");
        parent.credential.source = original.clone().map_or(Source::Managed, initial);
        parent.credential.reaches = names(&["model", "git"]);
        for grants in [
            vec![],
            vec![names(&["gone", "git"]), names(&["gone", "chat"])],
        ] {
            parent.credential.service_grants = grants
                .into_iter()
                .enumerate()
                .map(|(i, services)| SandboxServiceGrant {
                    services,
                    authorized_by: parent.owner.clone(),
                    authorized_at: NOW.into(),
                    credential_generation_floor: i as u64 + 1,
                })
                .collect();
            for services in [
                None,
                Some(vec![]),
                Some(names(&["model"])),
                Some(names(&["git", "model"])),
                Some(names(&["model", "git", "model"])),
            ] {
                for connection in &choices {
                    parent.credential.service_scope =
                        services
                            .as_ref()
                            .map(|services| SandboxServiceScopeRevision {
                                revision: 1,
                                services: services.clone(),
                                connection: connection.clone(),
                                authorized_by: parent.owner.clone(),
                                authorized_at: NOW.into(),
                                credential_generation_floor: 3,
                                runtime: RuntimeBinding {
                                    runtime_id: "runtime".into(),
                                    runtime_version: "image".into(),
                                    provision_generation: Some(1),
                                    bound_at: NOW.into(),
                                    boot_id: None,
                                },
                                runtime_services: parent.credential.reaches.clone(),
                            });
                    let old = &parent.credential;
                    let scope = credential_key_scope(&parent);
                    assert_eq!(scope.services, old.effective_reaches());
                    assert_eq!(scope.connection.as_ref(), old.selected_connection());
                    assert_eq!(scope.repository, old.selected_repository_connection());
                    let floor = cma_auth::retirement_custody::generation_floor(
                        old.service_scope
                            .as_ref()
                            .map(|s| s.credential_generation_floor),
                        old.service_grants
                            .last()
                            .map(|g| g.credential_generation_floor),
                    );
                    assert_eq!(floor, old.service_access_generation_floor());
                }
            }
        }
    }
}
