use cma_documents::deliverable_reference::*;
use cma_documents::deliverable_reference_rules as rules;
use cma_types::AgentId;

const DOCUMENT_MARKER: &str = "<!--cma-deliverable:v1:eyJhZ2VudF9pZCI6ImFndF92MSIsInJlc291cmNlIjp7ImtpbmQiOiJkb2N1bWVudCIsImlkIjoiZG9jXzExMTExMTExMTExMTExMTExMTExMTExMTExMTExMTExIiwicmV2aXNpb24iOjd9LCJuYW1lIjoiRXhhbXBsZS5tZCIsIm1lZGlhX3R5cGUiOiJ0ZXh0L21hcmtkb3duIiwic2l6ZV9ieXRlcyI6NSwic2hhMjU2IjoiYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYSJ9-->";
const LIVE_FILE_MARKER: &str = "<!--cma-deliverable:v1:eyJhZ2VudF9pZCI6ImFndF92MSIsInJlc291cmNlIjp7ImtpbmQiOiJsaXZlX2ZpbGUiLCJwYXRoIjoiZXhwb3J0cy9kYXRhLmpzb24ifSwibmFtZSI6ImRhdGEuanNvbiIsIm1lZGlhX3R5cGUiOiJhcHBsaWNhdGlvbi9vY3RldC1zdHJlYW0iLCJzaXplX2J5dGVzIjowLCJzaGEyNTYiOiJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiIn0-->";

fn document() -> DeliverableReference {
    DeliverableReference {
        agent_id: AgentId("agt_v1".into()),
        resource: DeliverableResource::Document {
            id: "doc_11111111111111111111111111111111".into(),
            revision: 7,
        },
        name: "Example.md".into(),
        media_type: "text/markdown".into(),
        size_bytes: 5,
        sha256: "a".repeat(64),
    }
}

#[test]
fn delivery_identity_refuses_failed_encoding() {
    assert_eq!(
        rules::delivery_identity_bytes::<()>(Ok(vec![0, 255])),
        Ok(vec![0, 255])
    );
    assert_eq!(rules::delivery_identity_bytes::<()>(Ok(vec![])), Ok(vec![]));
    assert_eq!(
        rules::delivery_identity_bytes(Err(())),
        Err(InvalidDeliverableReference)
    );
}

#[test]
fn deliverable_v1_wire_is_stable() {
    let document = document();
    let revision = cma_documents::document_artifacts::DocumentRevision {
        revision: 7,
        title: "  Example  ".into(),
        sha256: "a".repeat(64),
        size_bytes: 5,
        created_at: "2026-10-22T00:00:00Z".into(),
        author_subject: "fixture".into(),
    };
    assert_eq!(
        DeliverableReference::document(
            document.agent_id.clone(),
            "doc_11111111111111111111111111111111".into(),
            &revision,
        ),
        document
    );
    assert_eq!(document.marker().unwrap(), DOCUMENT_MARKER);
    assert_eq!(
        document.id().unwrap(),
        "delivery_16b626a27332a49f1f25597d8887a237ae52d278249870d53f2890472c858a6a"
    );
    assert_eq!(
        references(DOCUMENT_MARKER, &document.agent_id)
            .unwrap()
            .as_slice(),
        std::slice::from_ref(&document)
    );
    let file = DeliverableReference {
        agent_id: document.agent_id.clone(),
        resource: DeliverableResource::LiveFile {
            path: "exports/data.json".into(),
        },
        name: "data.json".into(),
        media_type: "application/json".into(),
        size_bytes: 0,
        sha256: "b".repeat(64),
    };
    assert_eq!(file.marker().unwrap(), LIVE_FILE_MARKER);
    assert_eq!(
        file.id().unwrap(),
        "delivery_a67c43b6d76823ac803d65873b00a7ef1718cd0f6f2a550f7bf9931be6b82831"
    );
    let decoded = references(LIVE_FILE_MARKER, &file.agent_id).unwrap();
    assert_eq!(decoded[0].media_type, "application/octet-stream");
    assert_eq!(decoded[0].id().unwrap(), file.id().unwrap());
    assert_eq!(file_name("  a/b\\c\u{85}d  "), "a_b_c_d");
    assert_eq!(file_name(".."), "deliverable");
    assert_eq!(file_name(&format!("{}é", "x".repeat(149))), "x".repeat(149));
}

#[test]
fn references_preserve_fences_and_owner() {
    let agent = AgentId("agt_v1".into());
    let fenced = format!(
        "~~~json\n{DOCUMENT_MARKER}\n~~\n{DOCUMENT_MARKER}\n~~~~ nonblank\n{DOCUMENT_MARKER}\n~~~~"
    );
    assert!(references(&fenced, &agent).unwrap().is_empty());
    let visible =
        format!("{fenced}\n{DOCUMENT_MARKER}\n{DOCUMENT_MARKER}\nééé\n{LIVE_FILE_MARKER}");
    let results = references(&visible, &agent).unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].marker().unwrap(), DOCUMENT_MARKER);
    assert_eq!(results[1].marker().unwrap(), LIVE_FILE_MARKER);
    let foreign = references(DOCUMENT_MARKER, &AgentId("agt_other".into())).unwrap_err();
    assert_eq!(foreign, InvalidDeliverableReference);
    assert_eq!(foreign.to_string(), "Invalid deliverable reference");
    let unicode_fence = format!(
        "\u{2003}~~~~markdown\n{DOCUMENT_MARKER}\n~~~~\u{00a0}\t\n{LIVE_FILE_MARKER}"
    );
    let visible = references(&unicode_fence, &agent).unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].marker().unwrap(), LIVE_FILE_MARKER);
    assert_eq!(
        references(
            &format!("<!--cma-deliverable:v1:{}-->", "a".repeat(4097)),
            &agent
        ),
        Err(InvalidDeliverableReference)
    );
    let rendered: Vec<_> = (1..=33)
        .map(|revision| {
            let mut record = document();
            record.resource = DeliverableResource::Document {
                id: "doc_11111111111111111111111111111111".into(),
                revision,
            };
            record.marker().unwrap()
        })
        .collect();
    assert_eq!(
        references(&rendered[..32].join("\n"), &agent)
            .unwrap()
            .len(),
        32
    );
    assert_eq!(
        references(&rendered.join("\n"), &agent),
        Err(InvalidDeliverableReference)
    );
}

#[test]
fn deliverable_markers_validate_their_actual_resource_fields() {
    let mut live = DeliverableReference {
        agent_id: AgentId("agt_v1".into()),
        resource: DeliverableResource::LiveFile {
            path: "annual/reports/é.json".into(),
        },
        name: "é.json".into(),
        media_type: "application/json".into(),
        size_bytes: 0,
        sha256: "b".repeat(64),
    };
    assert!(live.marker().is_ok());
    live.name = "reports".into();
    assert_eq!(live.marker(), Err(InvalidDeliverableReference));
    live.resource = DeliverableResource::LiveFile {
        path: String::new(),
    };
    live.name = "deliverable".into();
    assert_eq!(live.marker(), Err(InvalidDeliverableReference));

    let mut artifact = DeliverableReference {
        agent_id: AgentId("agt_v1".into()),
        resource: DeliverableResource::AgentArtifact {
            id: format!("art_{}", "0".repeat(64)),
        },
        name: "chart.webp".into(),
        media_type: "image/webp".into(),
        size_bytes: 1,
        sha256: "a".repeat(64),
    };
    assert!(artifact.marker().is_ok());
    artifact.resource = DeliverableResource::AgentArtifact {
        id: format!("doc_{}", "0".repeat(32)),
    };
    assert_eq!(artifact.marker(), Err(InvalidDeliverableReference));

    let mut document = document();
    assert_eq!(document.marker().unwrap(), DOCUMENT_MARKER);
    document.resource = DeliverableResource::Document {
        id: "doc_11111111111111111111111111111111".into(),
        revision: 0,
    };
    assert_eq!(document.marker(), Err(InvalidDeliverableReference));
}

#[test]
fn deliverable_file_name_preserves_utf8_cutoff_and_reserved_name_behavior() {
    let prefix = "x".repeat(148);
    assert_eq!(file_name(&format!("{prefix}éz")), format!("{prefix}é"));
    assert_eq!(file_name(&format!("{prefix}€z")), prefix);
    assert_eq!(file_name("  -annual_report_  "), "-annual_report_");
    assert_eq!(file_name("."), "deliverable");
    assert_eq!(file_name(" . "), ".");
    assert_eq!(file_name(" .. "), "..");
    assert_eq!(file_name("\u{2003}\u{00a0}"), "deliverable");
}

#[test]
fn reference_validation_preserves_exact_boundaries() {
    let artifact = format!("art_{}", "0".repeat(64));
    assert!(rules::valid_artifact_id(&artifact));
    assert!(!rules::valid_artifact_id(&format!(
        "art_{}",
        "A".repeat(64)
    )));
    assert!(rules::artifact_reference(
        &artifact,
        "image/webp",
        1_048_576
    ));
    assert!(!rules::artifact_reference(&artifact, "image/svg+xml", 1));
    assert!(!rules::artifact_reference(&artifact, "image/webp", 0));
    let id = b"doc_11111111111111111111111111111111";
    assert!(rules::document_reference(id, 1, "text/markdown", 1));
    assert!(!rules::document_reference(id, 0, "text/markdown", 1));
    assert!(rules::live_reference(true, 1, "x", "x", true, 0, 0));
    assert!(!rules::live_reference(true, 0, "x", "x", true, 0, 0));
    assert!(!rules::live_reference(true, 1, "x", "y", true, 0, 0));
    assert!(rules::reference_header(128, "Notes", &[b'a'; 64]));
    assert!(!rules::reference_header(
        128,
        "dir/Notes",
        &[b'a'; 64]
    ));
    assert!(!rules::reference_header(129, "Notes", &[b'a'; 64]));
    assert!(rules::marker_length(4096));
    assert!(!rules::marker_length(4097));
    assert_eq!(rules::legacy_media(true), Some("application/octet-stream"));
    assert_eq!(rules::legacy_media(false), None);
    assert_eq!(rules::file_character('\u{85}'), '_');
    assert_eq!(rules::file_character('é'), 'é');
    assert!(rules::file_name_fits(148, 2));
    assert!(!rules::file_name_fits(149, 2));
    assert!(rules::file_name_default(false, ".."));
    assert!(!rules::file_name_default(false, "notes"));
    assert_eq!(
        rules::marker_line(Some(('~', 4)), '~', 3, true).fence,
        Some(('~', 4))
    );
    assert_eq!(rules::marker_line(Some(('~', 4)), '~', 4, true).fence, None);
    assert!(!rules::marker_line(Some(('~', 4)), '~', 4, true).read_marker);
    assert!(rules::reference_owner("agt_v1", "agt_v1"));
    assert!(!rules::reference_owner("agt_v1", "agt_v2"));
    assert!(rules::reference_count(32));
    assert!(!rules::reference_count(33));
}

#[test]
fn reference_retention_skips_duplicates_at_capacity() {
    let mut ids: Vec<String> = (0..31).map(|index| format!("delivery_{index}")).collect();
    assert_eq!(rules::reference_retention(&ids, "delivery_31"), Some(true));
    ids.push("delivery_31".to_owned());
    assert_eq!(rules::reference_retention(&ids, "delivery_0"), Some(false));
    assert_eq!(rules::reference_retention(&ids, "delivery_32"), None);
}
