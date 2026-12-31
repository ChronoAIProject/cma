use cma_documents::agent_artifact_admission::{
    artifact_capacity_step, has_artifact_capacity, valid_artifact_publication_key,
    MAX_AGENT_ARTIFACTS,
};

#[test]
fn artifact_publication_keys_allow_spaces_and_count_utf8_bytes() {
    assert!(valid_artifact_publication_key(b" "));
    assert!(valid_artifact_publication_key("café".as_bytes()));
    assert!(valid_artifact_publication_key(&[b'a'; 255]));
    for key in [b"".as_slice(), b"\0", b"\x1f", b"\x7f", &[b'a'; 256]] {
        assert!(!valid_artifact_publication_key(key));
    }
    assert!(valid_artifact_publication_key(
        format!(" {}", "é".repeat(127)).as_bytes()
    ));
    assert!(!valid_artifact_publication_key("é".repeat(128).as_bytes()));
}

#[test]
fn artifact_capacity_refuses_new_content_at_256() {
    assert_eq!(MAX_AGENT_ARTIFACTS, 256);
    assert!(has_artifact_capacity(0));
    assert!(has_artifact_capacity(255));
    assert!(!has_artifact_capacity(256));
    assert!(!has_artifact_capacity(u64::MAX));
}

#[test]
fn artifact_capacity_counts_only_the_same_agent() {
    assert_eq!(artifact_capacity_step("wanted", "other", 255), Some(255));
    assert_eq!(artifact_capacity_step("wanted", "wanted", 254), Some(255));
    assert_eq!(artifact_capacity_step("wanted", "wanted", 255), None);
    assert_eq!(artifact_capacity_step("wanted", "other", 256), None);
    assert_eq!(artifact_capacity_step("wanted", "wanted", u64::MAX), None);
}
