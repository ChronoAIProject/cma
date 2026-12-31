use base64::{engine::general_purpose::STANDARD, Engine as _};
use cma_documents::agent_artifact_requests::{
    AgentArtifactMetadata, ArtifactPageRequest, InvalidAgentArtifactRequest, PublishAgentArtifact,
};

fn request(name: &str, media_type: &str, content_base64: &str) -> PublishAgentArtifact {
    PublishAgentArtifact {
        name: name.into(),
        media_type: media_type.into(),
        content_base64: content_base64.into(),
    }
}

#[test]
fn artifact_request_keeps_the_json_and_decoding_contract() {
    let literal = r#"{"name":"notes.txt","media_type":"text/plain","content_base64":"eA=="}"#;
    let upload: PublishAgentArtifact = serde_json::from_str(literal).unwrap();
    assert_eq!(upload, request("notes.txt", "text/plain", "eA=="));
    assert_eq!(serde_json::to_string(&upload).unwrap(), literal);
    assert_eq!(upload.content().unwrap(), b"x");
    assert!(serde_json::from_str::<PublishAgentArtifact>(
        r#"{"name":"notes.txt","media_type":"text/plain","content_base64":"eA==","owner":"other"}"#
    )
    .is_err());

    let record = r#"{"id":"art_fixture","agent_id":"agt_fixture","name":"notes.txt","media_type":"text/plain","size_bytes":1,"sha256":"fixture","created_at":"2026-01-01T00:00:00Z"}"#;
    let metadata: AgentArtifactMetadata = serde_json::from_str(record).unwrap();
    assert_eq!(metadata.agent_id.as_str(), "agt_fixture");
    assert_eq!(metadata.size_bytes, 1);
    assert_eq!(serde_json::to_string(&metadata).unwrap(), record);
}

#[test]
fn artifact_upload_checks_name_media_and_canonical_bytes() {
    let accepted = "é".repeat(80);
    assert_eq!(
        request(&accepted, "image/webp", "eA==").content().unwrap(),
        b"x"
    );

    for name in [
        "",
        " notes",
        ".",
        "..",
        "a/b",
        "a\\b",
        "a\u{85}",
        &"é".repeat(81),
    ] {
        assert_eq!(
            request(name, "text/plain", "eA==").content(),
            Err(InvalidAgentArtifactRequest)
        );
    }
    for media in ["TEXT/PLAIN", "text/plain; charset=utf-8", "image/svg+xml"] {
        assert_eq!(
            request("notes", media, "eA==").content(),
            Err(InvalidAgentArtifactRequest)
        );
    }
    for contents in ["", "eA", "eB==", "eA==\n", "_w=="] {
        assert_eq!(
            request("notes", "text/plain", contents).content(),
            Err(InvalidAgentArtifactRequest)
        );
    }
    let maximum = vec![b'x'; 1_048_576];
    let encoded = STANDARD.encode(&maximum);
    assert_eq!(encoded.len(), 1_398_104);
    assert_eq!(
        request("notes", "text/plain", &encoded).content().unwrap(),
        maximum
    );
    let one_over = STANDARD.encode(vec![b'x'; 1_048_577]);
    assert_eq!(one_over.len(), 1_398_104);
    assert_eq!(
        request("notes", "text/plain", &one_over).content(),
        Err(InvalidAgentArtifactRequest)
    );
    let over_encoded_limit = "A".repeat(1_398_108);
    assert_eq!(
        request("notes", "text/plain", &over_encoded_limit).content(),
        Err(InvalidAgentArtifactRequest)
    );
    assert_eq!(
        InvalidAgentArtifactRequest.to_string(),
        "resource share command is invalid"
    );
}

#[test]
fn artifact_page_checks_both_limit_and_cursor() {
    let cursor = "art_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    assert_eq!(
        ArtifactPageRequest {
            limit: 50,
            cursor: Some(cursor.into())
        }
        .validate(),
        Ok(())
    );
    assert_eq!(
        ArtifactPageRequest {
            limit: 1,
            cursor: None
        }
        .validate(),
        Ok(())
    );
    for (limit, cursor) in [(0, None), (51, None), (1, Some("art_")), (50, Some(""))] {
        assert_eq!(
            ArtifactPageRequest {
                limit,
                cursor: cursor.map(str::to_owned)
            }
            .validate(),
            Err(InvalidAgentArtifactRequest)
        );
    }
}
