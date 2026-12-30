use cma_platform::profiles::revision_reads::{
    read_agent_revision, read_sandbox_revision, read_workspace_revision,
};
use cma_platform::profiles::{
    AgentProfileRevision, ProfileStoreError, SandboxProfileRevision, WorkspaceProfileRevision,
};
use mongodb::bson::{doc, Document};
use serde::de::DeserializeOwned;

fn decode<T: DeserializeOwned>(row: &Document) -> Result<T, ProfileStoreError> {
    let record = row
        .get_document("record")
        .map_err(|_| ProfileStoreError::Corrupt("decoder refused record".into()))?;
    mongodb::bson::deserialize_from_document(record.clone())
        .map_err(|error| ProfileStoreError::Corrupt(error.to_string()))
}

fn agent_row() -> Document {
    doc! {
        "profile_id": "agp_a",
        "revision": 7_i64,
        "record": {
            "profile_id": "agp_a",
            "revision": 7_i32,
            "content": {
                "thinking_effort": "minimal", "permission_level": "guarded",
                "skills": [], "system_prompt": "",
            },
            "digest": "4467076d76f47f63617af99761f10469a53e16a54caa033ae90fccbf93b77879",
            "published_at": "2026-11-14T00:00:00Z",
        }
    }
}

#[test]
fn immutable_agent_revision_checks_exact_id_int64_and_digest() {
    let row = agent_row();
    let revision = read_agent_revision(&row, decode::<AgentProfileRevision>).unwrap();
    assert_eq!(revision.profile_id.as_str(), "agp_a");
    assert_eq!(revision.revision, 7);
    assert_eq!(revision.published_at, "2026-11-14T00:00:00Z");
    assert_eq!(
        revision.digest,
        "4467076d76f47f63617af99761f10469a53e16a54caa033ae90fccbf93b77879"
    );

    let refusal = Err(ProfileStoreError::Corrupt(
        "agent profile revision fields or digest disagree".into(),
    ));
    let mut different = row.clone();
    different.insert("profile_id", "agp_b");
    assert_eq!(read_agent_revision(&different, decode), refusal);
    let mut wrong_type = row.clone();
    wrong_type.insert("revision", 7_i32);
    assert_eq!(read_agent_revision(&wrong_type, decode), refusal);
    let mut wrong_digest = row;
    wrong_digest
        .get_document_mut("record")
        .unwrap()
        .insert("digest", "stale");
    assert_eq!(read_agent_revision(&wrong_digest, decode), refusal);
}

#[test]
fn immutable_revision_preserves_typed_decoder_precedence_and_kind_errors() {
    let no_record = doc! { "revision": 6_i32 };
    assert_eq!(
        read_agent_revision(&no_record, decode),
        Err(ProfileStoreError::Corrupt("decoder refused record".into()))
    );

    let mut workspace = doc! { "profile_id": "wsp_a", "revision": 7_i64, "record": {
        "profile_id": "wsp_a", "revision": 7_i32,
        "content": {
            "location": { "type": "directory", "name": "source" }, "name": "source",
            "setup_commands": [], "agent_profiles": [],
        },
        "digest": "919fa1ec1d66f94d1e541af79e699388b55862b20338fde5bd509f7d01852014", "published_at": "2026-11-14T00:00:00Z",
    } };
    let admitted = read_workspace_revision(&workspace, decode).unwrap();
    assert_eq!(admitted.profile_id.as_str(), "wsp_a");
    assert_eq!(admitted.revision, 7);
    assert_eq!(
        admitted.digest,
        "919fa1ec1d66f94d1e541af79e699388b55862b20338fde5bd509f7d01852014"
    );
    workspace.remove("revision");
    assert_eq!(
        read_workspace_revision(&workspace, decode::<WorkspaceProfileRevision>),
        Err(ProfileStoreError::Corrupt(
            "workspace profile revision fields or digest disagree".into()
        ))
    );

    let mut sandbox = doc! { "profile_id": "sbp_a", "revision": 7_i64, "record": {
        "profile_id": "sbp_a", "revision": 7_i32,
        "content": {
            "cpu_millis": 0_i64, "memory_mib": 0_i64, "nyxid_services": [],
            "agent_provider": "codex", "model_access": "chronoai_managed",
            "max_workspaces": 0_i32, "max_agents_per_workspace": 0_i32,
            "workspace_profiles": [], "software_install_commands": [],
            "environment_variables": [],
        },
        "digest": "2e3e2fa40be16b4314606ee73f91cc15e748b67033cb01df692f59dbf6e1a87b", "published_at": "2026-11-14T00:00:00Z",
    } };
    let admitted = read_sandbox_revision(&sandbox, decode).unwrap();
    assert_eq!(admitted.profile_id.as_str(), "sbp_a");
    assert_eq!(admitted.revision, 7);
    assert_eq!(
        admitted.digest,
        "2e3e2fa40be16b4314606ee73f91cc15e748b67033cb01df692f59dbf6e1a87b"
    );
    sandbox.remove("revision");
    assert_eq!(
        read_sandbox_revision(&sandbox, decode::<SandboxProfileRevision>),
        Err(ProfileStoreError::Corrupt(
            "sandbox profile revision fields or digest disagree".into()
        ))
    );
}
