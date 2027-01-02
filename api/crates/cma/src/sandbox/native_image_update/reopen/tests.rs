use super::*;
use layer2_core::sandbox::{
    InitialServiceConnection, RepositoryCredentialRequirement, ServiceConnectionSelection,
};
use layer2_core::ServiceId;

#[test]
fn provider_credential_view_matches_the_original_record_equality() {
    use RepositoryCredentialRequirement as Need;
    use SandboxCredentialSource as Source;

    let connection = |service: &str, connection: &str, repository: &str, requirement| {
        Source::ManagedConnection {
            initial: InitialServiceConnection {
                selection: ServiceConnectionSelection {
                    service: ServiceId::new(service),
                    connection_id: connection.into(),
                },
                requirement,
                repository: repository.into(),
            },
        }
    };
    let sources = [
        Source::Managed,
        connection("git", "id", "owner/repo", Need::PublicRepositoryWrite),
        connection("git", "id", "owner/repo", Need::PublicRepositoryWrite),
        connection("other", "id", "owner/repo", Need::PublicRepositoryWrite),
        connection("git", "other", "owner/repo", Need::PublicRepositoryWrite),
        connection("git", "id", "owner/other", Need::PublicRepositoryWrite),
        connection("git", "id", "owner/repo", Need::PrivateRepositoryRead),
        Source::Provided {
            key_sha256: "receipt".into(),
        },
        Source::Provided {
            key_sha256: "other".into(),
        },
        Source::Binding {
            binding_id: "bound".into(),
            tool_endpoint: None,
        },
        Source::Binding {
            binding_id: "other".into(),
            tool_endpoint: None,
        },
        Source::Binding {
            binding_id: "bound".into(),
            tool_endpoint: Some(String::new()),
        },
        Source::Binding {
            binding_id: "bound".into(),
            tool_endpoint: Some("endpoint".into()),
        },
    ];
    let held = SandboxCredentialAuthority {
        generation: 7,
        provider_key_id: "key".into(),
        provider_state_version: 9,
        issued_at: "issued".into(),
        expires_at: "expiry".into(),
        grant_fingerprint: "grant".into(),
    };
    let authorities = [
        held.clone(),
        SandboxCredentialAuthority {
            generation: 8,
            ..held.clone()
        },
        SandboxCredentialAuthority {
            provider_key_id: "other".into(),
            ..held.clone()
        },
        SandboxCredentialAuthority {
            provider_state_version: 10,
            ..held.clone()
        },
        SandboxCredentialAuthority {
            issued_at: "later".into(),
            ..held.clone()
        },
        SandboxCredentialAuthority {
            expires_at: "later".into(),
            ..held.clone()
        },
        SandboxCredentialAuthority {
            grant_fingerprint: "other".into(),
            ..held.clone()
        },
    ];
    let check = |left, right, original, observed| {
        matches!(
            image_reopen_material(ImageReopenMaterialRead::Identity {
                sandbox: ("sandbox", "sandbox"),
                owner: ("owner", "owner"),
                source: (credential_source_view(left), credential_source_view(right)),
                authority: (
                    credential_authority_view(original),
                    credential_authority_view(observed)
                ),
            }),
            ImageReopenMaterialStep::CheckSource
        )
    };
    for left in &sources {
        for right in &sources {
            assert_eq!(check(left, right, &held, &held), left == right);
        }
    }
    for observed in &authorities {
        assert_eq!(
            check(&sources[0], &sources[0], &held, observed),
            &held == observed
        );
    }
}
