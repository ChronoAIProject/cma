use cma_core_store::agent_log_segments::{corrupt, required_nullable, SegmentCollections};
use layer2_core::{
    dependency_diagnostics::response_integrity::{scope, take, Branch},
    sandbox::store::SandboxStoreError,
};
use mongodb::{
    options::{Acknowledgment, ReadConcern},
    Client,
};
use serde_json::json;

async fn handles() -> SegmentCollections {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    SegmentCollections::new(&client.database("segments"))
}

#[tokio::test]
async fn each_segment_handle_opens_its_own_majority_collection() {
    let handles = handles().await;
    for (handle, name) in [
        (&handles.heads, "agent_log_heads"),
        (&handles.seals, "agent_log_segments"),
        (&handles.publications, "agent_log_publications"),
        (&handles.projections, "agent_log_projections"),
        (&handles.evidence, "agent_log_evidence"),
        (&handles.audits, "agent_log_audits"),
    ] {
        assert_eq!(handle.name(), name);
        assert_eq!(handle.read_concern(), Some(&ReadConcern::majority()));
        let write = handle.write_concern().unwrap();
        assert_eq!(write.w, Some(Acknowledgment::Majority), "{name}");
    }
}

#[tokio::test]
async fn all_copies_of_the_handles_share_the_observed_flag() {
    let handles = handles().await;
    let copy = handles.clone();
    assert!(!handles.observed() && !copy.observed());
    copy.note_observed();
    copy.note_observed();
    assert!(handles.observed() && copy.observed());
}

#[tokio::test]
async fn a_segment_error_names_its_caller_and_keeps_one_text() {
    let (line, error, rejection) = scope(async { (line!(), corrupt(), take().unwrap()) }).await;
    assert_eq!(rejection.branch, Branch::Segment);
    assert_eq!(rejection.file, "agent_log_handles.rs");
    assert_eq!(rejection.line, line);
    assert!(matches!(error, SandboxStoreError::Corrupt(text)
        if text == "Agent log segment identity, format or integrity is invalid"));
}

#[test]
fn a_nullable_segment_field_must_be_present() {
    #[derive(serde::Deserialize)]
    struct Row {
        #[serde(deserialize_with = "required_nullable")]
        value: Option<i64>,
    }
    let read = |row| serde_json::from_value::<Row>(row).map(|row| row.value);
    assert_eq!(read(json!({"value": 7})).unwrap(), Some(7));
    assert_eq!(read(json!({"value": null})).unwrap(), None);
    let missing = read(json!({})).unwrap_err().to_string();
    assert!(missing.contains("missing field `value`"), "{missing}");
    assert!(read(json!({"value": "7"})).is_err());
}
