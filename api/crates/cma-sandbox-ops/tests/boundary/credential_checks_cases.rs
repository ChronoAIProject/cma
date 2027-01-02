use cma_sandbox_ops::credential_checks::{
    credential_connection, credential_source, ConnectionAction, ConnectionInputs,
    InitialConnection, SourceAction, SourceAuthority, SourceObservations,
};
use cma_sandbox_ops::credential_replay::MaterialSource;

#[test]
fn supplied_digest_challenges_the_complete_authority() {
    let digest = "a".repeat(64);
    let provider = format!("provided-{digest}");
    let authority = SourceAuthority {
        provider_id: &provider,
        version: 1,
        expiry: "",
    };
    let source = MaterialSource::Provided {
        key_sha256: &digest,
    };
    let unread = SourceObservations::default();
    assert_eq!(
        credential_source(source, authority, false, unread),
        SourceAction::DigestValue
    );
    let observed = SourceObservations {
        digest: Some(&digest),
        ..unread
    };
    assert_eq!(
        credential_source(source, authority, false, observed),
        SourceAction::Accept
    );
    assert_eq!(
        credential_source(source, authority, true, observed),
        SourceAction::Refuse
    );
    assert_eq!(
        credential_source(
            source,
            SourceAuthority {
                version: 2,
                ..authority
            },
            false,
            observed
        ),
        SourceAction::Refuse
    );
    let wrong = SourceObservations {
        digest: Some("not the same"),
        ..unread
    };
    assert_eq!(
        credential_source(source, authority, false, wrong),
        SourceAction::Refuse
    );
    let malformed = MaterialSource::Provided { key_sha256: "a" };
    assert_eq!(
        credential_source(malformed, authority, false, unread),
        SourceAction::Refuse
    );
}

#[test]
fn selected_connection_and_repository_both_match() {
    let initial = InitialConnection {
        service: "github",
        id: "connection",
        repository: "owner/repo",
        public_write: false,
    };
    let legacy = ConnectionInputs {
        github: "github",
        revised: None,
        initial: Some(initial),
        route_id: Some("connection"),
    };
    assert_eq!(
        credential_connection(legacy, None, None),
        ConnectionAction::ValidateRoute
    );
    assert_eq!(
        credential_connection(legacy, Some(true), None),
        ConnectionAction::ReadRepository
    );
    let exact = Some(Some(("owner/repo", false)));
    assert_eq!(
        credential_connection(legacy, Some(true), exact),
        ConnectionAction::Accept
    );
    let wrong = Some(Some(("owner/repo", true)));
    assert_eq!(
        credential_connection(legacy, Some(true), wrong),
        ConnectionAction::Refuse
    );
    let cleared = ConnectionInputs {
        revised: Some(None),
        ..legacy
    };
    assert_eq!(
        credential_connection(cleared, Some(true), exact),
        ConnectionAction::Refuse
    );
    let absent = ConnectionInputs {
        route_id: None,
        ..cleared
    };
    assert_eq!(
        credential_connection(absent, None, None),
        ConnectionAction::Accept
    );
}
