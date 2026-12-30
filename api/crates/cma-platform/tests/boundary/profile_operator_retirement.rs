use cma_platform::profiles::operator_retirement::{
    require_retirable_profile, retirement_filter, retirement_update, verify_retired,
    RetirementDocument,
};
use cma_platform::profiles::{
    store::ProfileStoreError, ProfileAdminSummary, ProfileKind, ProfileLocator, ProfileVisibility,
};
use cma_types::{AgentProfileId, SandboxProfileId, SubjectId, WorkspaceProfileId};
use mongodb::bson::{doc, Bson, Document};

#[test]
fn retirement_update_changes_both_query_fields_and_aggregate() {
    assert_eq!(
        retirement_filter("agp_target", "agent", 7),
        doc! {
            "_id": "agp_target",
            "document_schema_version": 7_i64,
            "kind": "agent",
            "record.internal": { "$ne": true },
            "retired_at": Bson::Null,
        }
    );
    assert_eq!(
        retirement_update("2026-09-05T12:00:00Z"),
        doc! { "$set": {
            "updated_at": "2026-09-05T12:00:00Z",
            "retired_at": "2026-09-05T12:00:00Z",
            "record.updated_at": "2026-09-05T12:00:00Z",
            "record.retired_at": "2026-09-05T12:00:00Z",
        } }
    );
}

#[test]
fn operator_retirement_protects_only_the_default_of_the_selected_kind() {
    for locator in [
        ProfileLocator::Agent(AgentProfileId("agp_default_v2".into())),
        ProfileLocator::Workspace(WorkspaceProfileId("wkp_default_v2".into())),
        ProfileLocator::Sandbox(SandboxProfileId("sbp_default_v2".into())),
    ] {
        assert_eq!(
            require_retirable_profile(&locator),
            Err(ProfileStoreError::Protected)
        );
    }
    for locator in [
        ProfileLocator::Agent(AgentProfileId("agp_default_v2_extra".into())),
        ProfileLocator::Workspace(WorkspaceProfileId("agp_default_v2".into())),
        ProfileLocator::Sandbox(SandboxProfileId("sbp_user".into())),
    ] {
        assert_eq!(require_retirable_profile(&locator), Ok(()));
    }
}

fn decode(row: &Document) -> Result<ProfileAdminSummary, ProfileStoreError> {
    let id = row
        .get_str("_id")
        .map_err(|_| ProfileStoreError::Corrupt("missing profile id".into()))?;
    Ok(ProfileAdminSummary {
        kind: ProfileKind::Agent,
        id: id.into(),
        owner: SubjectId::new("owner"),
        name: "profile".into(),
        visibility: ProfileVisibility::Private,
        updated_at: "stored timestamp".into(),
        retired_at: row.get_str("retired_at").ok().map(str::to_owned),
    })
}

#[test]
fn operator_retirement_requires_already_retired_evidence_after_a_miss() {
    let active = doc! { "_id": "agp_target" };
    let retired = doc! { "_id": "agp_target", "retired_at": "first timestamp" };

    let updated = verify_retired(RetirementDocument::Updated(active.clone()), decode).unwrap();
    assert_eq!(updated.retired_at, None);
    assert_eq!(
        verify_retired(RetirementDocument::Existing(active), decode),
        Err(ProfileStoreError::Conflict)
    );

    let replay = verify_retired(RetirementDocument::Existing(retired), decode).unwrap();
    assert_eq!(replay.id, "agp_target");
    assert_eq!(replay.retired_at.as_deref(), Some("first timestamp"));
    assert_eq!(
        verify_retired(RetirementDocument::Existing(doc! {}), decode),
        Err(ProfileStoreError::Corrupt("missing profile id".into()))
    );
}
