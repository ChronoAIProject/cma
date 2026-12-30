use cma_platform::profiles::{
    content_digest,
    service_trust::{validate_workspace_profile, validate_workspace_revision},
    ProfileStoreError, ProfileVisibility, WorkspaceLocation, WorkspaceProfile,
    WorkspaceProfileContent, WorkspaceProfileRef, WorkspaceProfileRevision,
};
use cma_types::{SubjectId, WorkspaceProfileId};

#[test]
fn workspace_dependency_checks_identity_digest_and_content_in_order() {
    let wanted = WorkspaceProfileId("wsp_wanted".into());
    let reference = WorkspaceProfileRef::new(wanted.clone(), 3);
    let content = WorkspaceProfileContent {
        location: WorkspaceLocation::Directory {
            name: "workspace".into(),
        },
        name: "workspace".into(),
        setup_commands: Vec::new(),
        agent_profiles: Vec::new(),
    };
    let profile = WorkspaceProfile {
        internal: false,
        id: wanted.clone(),
        owner: SubjectId::new("owner-a"),
        name: "Workspace".into(),
        description: String::new(),
        visibility: ProfileVisibility::Private,
        draft: content.clone(),
        draft_version: 7,
        forked_from: None,
        uses_count: 0,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        retired_at: None,
    };
    assert_eq!(validate_workspace_profile(&reference, &profile), Ok(()));
    let other = WorkspaceProfileRef::new(WorkspaceProfileId("wsp_other".into()), 3);
    assert_eq!(
        validate_workspace_profile(&other, &profile),
        Err(ProfileStoreError::Corrupt(
            "referenced workspace profile aggregate identity does not match".into()
        )),
    );

    let mut revision = WorkspaceProfileRevision {
        profile_id: wanted,
        revision: 3,
        content,
        digest: content_digest(&profile.draft).unwrap(),
        published_at: "2026-01-01T00:00:00Z".into(),
    };
    assert_eq!(validate_workspace_revision(&reference, &revision), Ok(()));
    let wrong_number = WorkspaceProfileRef::new(reference.id.clone(), 2);
    let mismatch = ProfileStoreError::Corrupt(
        "referenced workspace profile revision identity or digest does not match".into(),
    );
    assert_eq!(
        validate_workspace_revision(&wrong_number, &revision),
        Err(mismatch.clone()),
    );
    revision.content.name.clear();
    assert_eq!(
        validate_workspace_revision(&reference, &revision),
        Err(mismatch),
    );
    revision.digest = content_digest(&revision.content).unwrap();
    assert!(matches!(
        validate_workspace_revision(&reference, &revision),
        Err(ProfileStoreError::Corrupt(message))
            if message.starts_with("referenced workspace profile revision content is invalid: ")
    ));
}
