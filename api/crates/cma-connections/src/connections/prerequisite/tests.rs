use cma_auth::auth::test_resources::sandbox;
use layer2_core::sandbox::{
    RepositoryCredentialRequirement, RuntimeBinding, SandboxCredentialSource, SandboxServiceGrant,
    SandboxServiceScopeRevision, ServiceConnectionSelection,
};

use super::*;

#[test]
fn claimed_scope_preserves_the_exact_repository_and_roster() {
    let names = |values: &[&str]| {
        values
            .iter()
            .map(|name| ServiceId::new(*name))
            .collect::<Vec<_>>()
    };
    let mut parent = sandbox("fixture-sandbox", "fixture-owner");
    let initial = InitialServiceConnection {
        selection: ServiceConnectionSelection {
            service: ServiceId::new("api-github"),
            connection_id: "chosen".into(),
        },
        requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
        repository: "fixture/project".into(),
    };
    let credential = &mut parent.credential;
    credential.source = SandboxCredentialSource::ManagedConnection {
        initial: initial.clone(),
    };
    credential.reaches = names(&["tool-b", "api-github"]);
    credential.service_grants.push(SandboxServiceGrant {
        services: names(&["tool-a", "tool-b"]),
        authorized_by: parent.owner.clone(),
        authorized_at: parent.created_at.clone(),
        credential_generation_floor: 1,
    });
    let (services, repository) = prerequisite_scope(credential);
    assert_eq!(services, names(&["api-github", "tool-a", "tool-b"]));
    assert_eq!(repository, Some(&initial));

    let revised_services = names(&["tool-b", "api-github", "tool-b"]);
    for (connection, retained) in [
        (None, None),
        (
            Some(ServiceConnectionSelection {
                service: initial.selection.service.clone(),
                connection_id: "replacement".into(),
            }),
            None,
        ),
        (
            Some(ServiceConnectionSelection {
                service: ServiceId::new("tool-b"),
                connection_id: "chosen".into(),
            }),
            None,
        ),
        (Some(initial.selection.clone()), Some(&initial)),
    ] {
        credential.service_scope = Some(SandboxServiceScopeRevision {
            revision: 1,
            services: revised_services.clone(),
            connection,
            authorized_by: parent.owner.clone(),
            authorized_at: parent.created_at.clone(),
            credential_generation_floor: 1,
            runtime: RuntimeBinding {
                runtime_id: "fixture-runtime".into(),
                runtime_version: "fixture-image".into(),
                provision_generation: Some(1),
                bound_at: parent.created_at.clone(),
                boot_id: None,
            },
            runtime_services: credential.reaches.clone(),
        });
        let (services, repository) = prerequisite_scope(credential);
        assert_eq!(services, revised_services);
        assert_eq!(repository, retained);
    }
    let revision = credential.service_scope.as_mut().unwrap();
    revision.services.clear();
    revision.connection = None;
    assert_eq!(prerequisite_scope(credential), (Vec::new(), None));
}
